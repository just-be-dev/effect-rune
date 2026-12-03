//! The standard services a TS-only app gets (docs/DESIGN.md section 6.2): HTTP, preferences,
//! files, shell, notifications (`notify`) and socket streams (`socket`), registered as host functions. `@just-be/effect-rune/services` is their typed
//! TS side (`RuneHttp`, `RunePrefs`, `RuneFiles`, `RuneShell`); the names and JSON shapes here
//! are that module's contract. Every call runs on its own thread (`HostFunctions::add_blocking`),
//! so blocking I/O is fine.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use effect_rune_js::HostFunctions;
use rune::dirs::AppDirs;
use rune::prefs::Prefs;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Where the services keep the app's things.
#[derive(Clone, Debug)]
pub struct ServiceConfig {
    /// Names the app's folders (`AppDirs`) and its preferences file.
    pub app_id: String,
    /// The app's name, as notifications show it (Windows, Linux).
    pub name: String,
    /// A PNG for the app's notifications (Windows).
    pub icon: Option<PathBuf>,
    /// Keeps the app's folders (`config`, `data`, `cache`, `logs`) under this one, with the
    /// preferences in `config/prefs.json`, instead of the platform's (tests, sandboxes).
    pub root: Option<PathBuf>,
}

impl ServiceConfig {
    /// The services of app `app_id`, named after it, in the platform's folders.
    pub fn new(app_id: impl Into<String>) -> Self {
        let app_id = app_id.into();
        ServiceConfig {
            name: app_id.clone(),
            app_id,
            icon: None,
            root: None,
        }
    }

    fn prefs(&self) -> Prefs {
        match &self.root {
            Some(r) => Prefs::at(r.join("config").join("prefs.json")),
            None => Prefs::open(&self.app_id),
        }
    }
}

/// Adds every standard service to `host`.
pub fn install(host: HostFunctions, config: &ServiceConfig) -> HostFunctions {
    let host = http(host);
    let host = prefs(host, config);
    let host = files(host, config);
    let host = crate::notify::install(host, config);
    let host = crate::socket::install(host);
    shell(host)
}

// ---------------------------------------------------------------------------------------------
// The window's services: clipboard, opening URLs and paths, file dialogs

/// Adds the services that need the app's event loop (they run in an `AppHandle::update`):
/// `effect-rune/shell.openUrl`, `shell.openPath`, `clipboard.write`, `clipboard.read`, and the
/// `files.openDialog` / `files.saveDialog` / `files.folderDialog` dialogs. `_lens` only names the
/// state type.
pub fn install_ui<S: 'static>(
    host: HostFunctions,
    handle: rune::AppHandle<S>,
    _lens: fn(&mut S) -> &mut effect_rune::EffectView<S>,
) -> HostFunctions {
    /// Runs `f` on the UI thread and waits for what it sends back.
    fn on_ui<S: 'static, R: Send + 'static>(
        handle: &rune::AppHandle<S>,
        f: impl FnOnce(&mut rune::Tx, std::sync::mpsc::Sender<R>) + Send + 'static,
    ) -> Result<R, String> {
        let (tx, rx) = std::sync::mpsc::channel();
        handle.update(move |_, t| f(t, tx));
        rx.recv().map_err(|_| "the app closed".to_owned())
    }
    let h = handle.clone();
    let host = host.add_blocking("effect-rune/shell.openUrl", move |a: UrlArg| {
        on_ui(&h, move |t, r| {
            let _ = r.send(t.open_url(&a.url).map_err(|e| e.to_string()));
        })?
    });
    let h = handle.clone();
    let host = host.add_blocking("effect-rune/shell.openPath", move |p: PathArg| {
        let path = expand(&p.path);
        on_ui(&h, move |t, r| {
            let _ = r.send(t.open_path(&path).map_err(|e| e.to_string()));
        })?
    });
    let h = handle.clone();
    let host = host.add_blocking("effect-rune/clipboard.write", move |a: TextArg| {
        on_ui(&h, move |t, r| {
            t.copy(a.text);
            let _ = r.send(());
        })
    });
    let h = handle.clone();
    let host = host.add_blocking("effect-rune/clipboard.read", move |(): ()| {
        on_ui(&h, move |t, r| {
            t.read_clipboard(move |_: &mut S, c: &rune::ClipboardContent, _| {
                let _ = r.send(c.text().to_owned());
            });
        })
    });
    let mut host = host;
    for (name, kind) in [
        ("effect-rune/files.openDialog", rune::FileDialogKind::Open),
        ("effect-rune/files.saveDialog", rune::FileDialogKind::Save),
        (
            "effect-rune/files.folderDialog",
            rune::FileDialogKind::Folder,
        ),
    ] {
        let h = handle.clone();
        host = host.add_blocking(name, move |d: DialogArg| {
            let options = d.options();
            let answer = on_ui(&h, move |t, r| {
                let done = move |_: &mut S, res: rune::FileDialogResult, _: &mut rune::Tx| {
                    let _ = r.send(res);
                };
                match kind {
                    rune::FileDialogKind::Open => t.open_file(options, done),
                    rune::FileDialogKind::Save => t.save_file(options, done),
                    rune::FileDialogKind::Folder => t.open_folder(options, done),
                }
            })?;
            answer
                .map(|p| p.map(|p| p.display().to_string()))
                .map_err(|e| e.to_string())
        });
    }
    host
}

#[derive(Deserialize)]
struct UrlArg {
    url: String,
}

#[derive(Deserialize)]
struct TextArg {
    text: String,
}

/// A dialog's options, as `RuneFiles.openDialog` sends them.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct DialogArg {
    title: Option<String>,
    directory: Option<String>,
    file_name: Option<String>,
    filters: Vec<(String, Vec<String>)>,
}

impl DialogArg {
    fn options(self) -> rune::FileDialogOptions {
        rune::FileDialogOptions {
            title: self.title.unwrap_or_default(),
            directory: self.directory.map(|d| expand(&d)),
            file_name: self.file_name,
            filters: self.filters,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// HTTP

/// An HTTP request, as `RuneHttp.request` sends it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    /// A UTF-8 body.
    #[serde(default)]
    pub body: Option<String>,
    /// A binary body, base64.
    #[serde(default)]
    pub body_base64: Option<String>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// What came back. Non-2xx statuses are responses, not errors; a transport failure is an error.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// The body when it is UTF-8, else `None` and `body_base64` holds it.
    pub body: Option<String>,
    pub body_base64: Option<String>,
}

/// Bodies above this fail the call rather than fill the JS heap.
const MAX_BODY: u64 = 32 << 20;

pub fn http_request(r: HttpRequest) -> Result<HttpResponse, String> {
    use ureq::http;
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_millis(r.timeout_ms.unwrap_or(30_000))))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let method = http::Method::from_bytes(r.method.to_ascii_uppercase().as_bytes())
        .map_err(|_| format!("bad HTTP method {:?}", r.method))?;
    let mut b = http::Request::builder().method(method).uri(&r.url);
    for (k, v) in &r.headers {
        b = b.header(k, v);
    }
    let body = match (r.body, r.body_base64) {
        (Some(text), _) => Some(text.into_bytes()),
        (None, Some(b64)) => Some(
            B64.decode(b64)
                .map_err(|e| format!("bad base64 body: {e}"))?,
        ),
        (None, None) => None,
    };
    let response = match body {
        Some(bytes) => agent.run(b.body(bytes).map_err(|e| e.to_string())?),
        None => agent.run(b.body(()).map_err(|e| e.to_string())?),
    };
    let mut response = response.map_err(|e| format!("{} {}: {e}", r.method, r.url))?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_owned(),
                String::from_utf8_lossy(v.as_bytes()).into_owned(),
            )
        })
        .collect();
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_vec()
        .map_err(|e| format!("reading the body of {}: {e}", r.url))?;
    let (body, body_base64) = match String::from_utf8(bytes) {
        Ok(text) => (Some(text), None),
        Err(e) => (None, Some(B64.encode(e.into_bytes()))),
    };
    Ok(HttpResponse {
        status,
        headers,
        body,
        body_base64,
    })
}

fn http(host: HostFunctions) -> HostFunctions {
    host.add_blocking("effect-rune/http.request", http_request)
}

// ---------------------------------------------------------------------------------------------
// Preferences

#[derive(Deserialize)]
struct Key {
    key: String,
}

#[derive(Deserialize)]
struct Set {
    key: String,
    value: Value,
}

fn prefs(host: HostFunctions, config: &ServiceConfig) -> HostFunctions {
    let store = Arc::new(Mutex::new(config.prefs()));
    let (get, set, remove, keys) = (store.clone(), store.clone(), store.clone(), store);
    host.add_blocking("effect-rune/prefs.get", move |k: Key| {
        Ok::<_, String>(get.lock().map_err(|e| e.to_string())?.get::<Value>(&k.key))
    })
    .add_blocking("effect-rune/prefs.set", move |s: Set| {
        set.lock()
            .map_err(|e| e.to_string())?
            .set(&s.key, &s.value)
            .map_err(|e| format!("saving preference {:?}: {e}", s.key))
    })
    .add_blocking("effect-rune/prefs.remove", move |k: Key| {
        remove
            .lock()
            .map_err(|e| e.to_string())?
            .remove(&k.key)
            .map_err(|e| format!("removing preference {:?}: {e}", k.key))
    })
    .add_blocking("effect-rune/prefs.keys", move |(): ()| {
        pref_keys(&*keys.lock().map_err(|e| e.to_string())?)
    })
}

/// The stored keys, sorted. `Prefs` has no key listing; its file is the whole store, written on
/// every change.
fn pref_keys(store: &Prefs) -> Result<Vec<String>, String> {
    let Some(path) = store.path() else {
        return Ok(Vec::new());
    };
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice::<BTreeMap<String, Value>>(&bytes)
            .map(|m| m.into_keys().collect())
            .map_err(|e| format!("reading {}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("reading {}: {e}", path.display())),
    }
}

// ---------------------------------------------------------------------------------------------
// Files

/// `~` and `~/...` (also `~\...` on Windows) become the home folder, Rune's `dirs::home()`:
/// `HOME`, or `USERPROFILE` on Windows. Other paths are used as given.
pub fn expand(path: &str) -> PathBuf {
    if path == "~" {
        if let Some(h) = rune::dirs::home() {
            return h;
        }
    } else if let Some(rest) = path
        .strip_prefix("~/")
        .or_else(|| path.strip_prefix("~\\").filter(|_| cfg!(windows)))
        && let Some(h) = rune::dirs::home()
    {
        return h.join(rest);
    }
    PathBuf::from(path)
}

#[derive(Deserialize)]
struct PathArg {
    path: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Write_ {
    path: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    base64: Option<String>,
}

/// What `RuneFiles.stat` returns.
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Stat {
    pub is_file: bool,
    pub is_dir: bool,
    pub size: u64,
    /// Milliseconds since the Unix epoch.
    pub modified_ms: Option<f64>,
}

/// One entry of `RuneFiles.list`.
#[derive(Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
}

fn io_err(what: &str, path: &Path) -> impl Fn(std::io::Error) -> String {
    let msg = format!("{what} {}", path.display());
    move |e| format!("{msg}: {e}")
}

fn write_file(w: Write_) -> Result<(), String> {
    let path = expand(&w.path);
    let bytes = match (w.text, w.base64) {
        (Some(t), _) => t.into_bytes(),
        (None, Some(b)) => B64.decode(b).map_err(|e| format!("bad base64: {e}"))?,
        (None, None) => Vec::new(),
    };
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(io_err("creating", dir))?;
    }
    // Written beside it and renamed, so a crash never leaves half a file.
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    std::fs::write(&tmp, bytes).map_err(io_err("writing", &tmp))?;
    std::fs::rename(&tmp, &path).map_err(io_err("writing", &path))
}

fn stat(p: PathArg) -> Result<Option<Stat>, String> {
    let path = expand(&p.path);
    let meta = match std::fs::metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err("reading", &path)(e)),
    };
    let modified_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64() * 1000.0);
    Ok(Some(Stat {
        is_file: meta.is_file(),
        is_dir: meta.is_dir(),
        size: meta.len(),
        modified_ms,
    }))
}

fn list(p: PathArg) -> Result<Vec<Entry>, String> {
    let path = expand(&p.path);
    let mut out = Vec::new();
    for e in std::fs::read_dir(&path).map_err(io_err("listing", &path))? {
        let e = e.map_err(io_err("listing", &path))?;
        out.push(Entry {
            name: e.file_name().to_string_lossy().into_owned(),
            is_dir: e.file_type().is_ok_and(|t| t.is_dir()),
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

fn files(host: HostFunctions, config: &ServiceConfig) -> HostFunctions {
    let dirs = AppDirs::new(&config.app_id).map(|d| {
        let under = |name: &str, p: &Path| match &config.root {
            Some(r) => r.join(name),
            None => p.to_path_buf(),
        };
        [
            ("config", Some(under("config", d.config()))),
            ("data", Some(under("data", d.data()))),
            ("cache", Some(under("cache", d.cache()))),
            ("logs", Some(under("logs", d.logs()))),
            ("home", d.home().map(Path::to_path_buf)),
            ("downloads", d.downloads().map(Path::to_path_buf)),
        ]
        .into_iter()
        .filter_map(|(k, p)| Some((k, p?.display().to_string())))
        .collect::<BTreeMap<_, _>>()
    });
    host.add_blocking("effect-rune/files.dirs", move |(): ()| {
        dirs.clone().ok_or("no home folder")
    })
    .add_blocking("effect-rune/files.readText", |p: PathArg| {
        let path = expand(&p.path);
        std::fs::read_to_string(&path).map_err(io_err("reading", &path))
    })
    .add_blocking("effect-rune/files.readBase64", |p: PathArg| {
        let path = expand(&p.path);
        std::fs::read(&path)
            .map(|b| B64.encode(b))
            .map_err(io_err("reading", &path))
    })
    .add_blocking("effect-rune/files.write", write_file)
    .add_blocking("effect-rune/files.stat", stat)
    .add_blocking("effect-rune/files.list", list)
    .add_blocking("effect-rune/files.makeDir", |p: PathArg| {
        let path = expand(&p.path);
        std::fs::create_dir_all(&path).map_err(io_err("creating", &path))
    })
    .add_blocking("effect-rune/files.remove", |p: PathArg| {
        let path = expand(&p.path);
        match std::fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(io_err("removing", &path)(e)),
            Ok(m) if m.is_dir() => {
                std::fs::remove_dir_all(&path).map_err(io_err("removing", &path))
            }
            Ok(_) => std::fs::remove_file(&path).map_err(io_err("removing", &path)),
        }
    })
}

// ---------------------------------------------------------------------------------------------
// Shell

/// A command to run, as `RuneShell.run` sends it. No shell parses it: `command` is the program.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellRun {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub stdin: Option<String>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// How it ended. `code` is `None` when a signal killed it.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ShellOutput {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

pub fn shell_run(r: ShellRun) -> Result<ShellOutput, String> {
    let mut cmd = Command::new(expand(&r.command));
    cmd.args(&r.args)
        .envs(&r.env)
        .stdin(if r.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = &r.cwd {
        cmd.current_dir(expand(cwd));
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("running {}: {e}", r.command))?;
    if let (Some(input), Some(mut stdin)) = (r.stdin, child.stdin.take()) {
        std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        });
    }
    let read = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        })
    };
    let out = child.stdout.take().map(|p| read(Box::new(p)));
    let err = child.stderr.take().map(|p| read(Box::new(p)));
    let deadline = r
        .timeout_ms
        .map(|ms| Instant::now() + Duration::from_millis(ms));
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "{} timed out after {} ms",
                r.command,
                r.timeout_ms.unwrap_or(0)
            ));
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let join = |h: Option<std::thread::JoinHandle<String>>| {
        h.and_then(|h| h.join().ok()).unwrap_or_default()
    };
    Ok(ShellOutput {
        code: status.code(),
        stdout: join(out),
        stderr: join(err),
    })
}

fn shell(host: HostFunctions) -> HostFunctions {
    host.add_blocking("effect-rune/shell.run", shell_run)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("effect-rune-runner-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn files_write_stat_list_remove() {
        let dir = temp("files");
        let file = dir.join("a/b.json");
        write_file(Write_ {
            path: file.display().to_string(),
            text: Some("{\"x\":1}".into()),
            base64: None,
        })
        .expect("write");
        assert_eq!(std::fs::read_to_string(&file).expect("read"), "{\"x\":1}");
        let s = stat(PathArg {
            path: file.display().to_string(),
        })
        .expect("stat")
        .expect("exists");
        assert!(s.is_file && !s.is_dir && s.size == 7 && s.modified_ms.is_some());
        let none = stat(PathArg {
            path: dir.join("nope").display().to_string(),
        })
        .expect("stat");
        assert_eq!(none, None);
        let entries = list(PathArg {
            path: dir.join("a").display().to_string(),
        })
        .expect("list");
        assert_eq!(
            entries,
            [Entry {
                name: "b.json".into(),
                is_dir: false
            }]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn expands_home() {
        // HOME, or USERPROFILE on Windows: whatever the platform calls it.
        let home = rune::dirs::home().expect("a home folder");
        assert!(home.is_absolute(), "{}", home.display());
        assert_eq!(expand("~"), home);
        assert_eq!(expand("~/x/y"), home.join("x/y"));
        assert_eq!(expand("/abs"), PathBuf::from("/abs"));
        assert_eq!(expand("~user/x"), PathBuf::from("~user/x"));
        if cfg!(windows) {
            assert_eq!(expand("~\\x"), home.join("x"));
            assert_eq!(expand(r"C:\abs"), PathBuf::from(r"C:\abs"));
        } else {
            // A backslash is an ordinary file name character here.
            assert_eq!(expand("~\\x"), PathBuf::from("~\\x"));
        }
    }

    type Cmd = (&'static str, &'static [&'static str]);

    /// A program that echoes stdin to stdout, writes `err` to stderr and exits 3; and one that
    /// takes about five seconds.
    #[cfg(unix)]
    fn echo_and_sleep() -> (Cmd, Cmd) {
        (
            ("/bin/sh", &["-c", "cat; echo err >&2; exit 3"]),
            ("sleep", &["5"]),
        )
    }
    #[cfg(windows)]
    fn echo_and_sleep() -> (Cmd, Cmd) {
        // `more` copies stdin; `ping -n 6` waits ~5 s (`timeout` refuses redirected stdin).
        (
            ("cmd", &["/C", "more & echo err 1>&2 & exit 3"]),
            ("ping", &["-n", "6", "127.0.0.1"]),
        )
    }

    #[test]
    fn shell_captures_output_code_and_timeout() {
        let ((echo, echo_args), (sleep, sleep_args)) = echo_and_sleep();
        let strings = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let out = shell_run(ShellRun {
            command: echo.into(),
            args: strings(echo_args),
            cwd: None,
            env: BTreeMap::new(),
            stdin: Some("hello".into()),
            timeout_ms: None,
        })
        .expect("run");
        assert_eq!(out.code, Some(3));
        // cmd's `more` and `echo` end lines with CRLF.
        assert_eq!(out.stdout.trim_end(), "hello");
        assert_eq!(out.stderr.trim_end(), "err");
        // A program found on PATH, run with a cwd given as `~`.
        let slow = shell_run(ShellRun {
            command: sleep.into(),
            args: strings(sleep_args),
            cwd: Some("~".into()),
            env: BTreeMap::new(),
            stdin: None,
            timeout_ms: Some(100),
        });
        assert!(slow.expect_err("timeout").contains("timed out"));
    }

    #[test]
    fn http_round_trip_against_a_local_server() {
        let server = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = server.local_addr().expect("addr").port();
        let t = std::thread::spawn(move || {
            let (mut s, _) = server.accept().expect("accept");
            let mut buf = [0u8; 4096];
            let mut req = Vec::new();
            // Headers, then the 5-byte body.
            while !String::from_utf8_lossy(&req).contains("\r\n\r\nhello") {
                let n = s.read(&mut buf).expect("read");
                if n == 0 {
                    break;
                }
                req.extend_from_slice(&buf[..n]);
            }
            s.write_all(
                b"HTTP/1.1 201 Created\r\ncontent-type: text/plain\r\nx-echo: yes\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok",
            )
            .expect("write");
            String::from_utf8_lossy(&req).into_owned()
        });
        let r = http_request(HttpRequest {
            method: "post".into(),
            url: format!("http://127.0.0.1:{port}/things?q=1"),
            headers: vec![("x-test".into(), "1".into())],
            body: Some("hello".into()),
            body_base64: None,
            timeout_ms: Some(5_000),
        })
        .expect("request");
        let seen = t.join().expect("server");
        assert!(seen.starts_with("POST /things?q=1 HTTP/1.1"), "{seen}");
        assert!(seen.to_ascii_lowercase().contains("x-test: 1"), "{seen}");
        assert_eq!(r.status, 201);
        assert_eq!(r.body.as_deref(), Some("ok"));
        assert!(r.headers.iter().any(|(k, v)| k == "x-echo" && v == "yes"));
    }

    #[test]
    fn prefs_round_trip_through_host_functions() {
        let dir = temp("prefs");
        let file = dir.join("config").join("prefs.json");
        let host = prefs(
            HostFunctions::new(),
            &ServiceConfig {
                root: Some(dir.clone()),
                ..ServiceConfig::new("test")
            },
        );
        assert_eq!(
            host.names(),
            [
                "effect-rune/prefs.get",
                "effect-rune/prefs.keys",
                "effect-rune/prefs.remove",
                "effect-rune/prefs.set"
            ]
        );
        // The store the functions share lives under the root.
        let config = ServiceConfig {
            root: Some(dir.clone()),
            ..ServiceConfig::new("test")
        };
        let mut store = config.prefs();
        assert_eq!(pref_keys(&store), Ok(vec![]), "no file yet");
        store.set("theme", &"dark").expect("set");
        store.set("size", &serde_json::json!([3, 4])).expect("set");
        assert!(file.exists(), "written under the root");
        let again = config.prefs();
        assert_eq!(again.get::<String>("theme").as_deref(), Some("dark"));
        assert_eq!(pref_keys(&again), Ok(vec!["size".into(), "theme".into()]));
        store.remove("theme").expect("remove");
        assert_eq!(pref_keys(&config.prefs()), Ok(vec!["size".into()]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
