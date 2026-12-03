//! Event → commit round trip with the app's JS in a Node or Bun child process, against the
//! in-process QuickJS runtime (`effect-rune-js`). See docs/design/node-backend.md.
//!
//! ```text
//! node-transport quickjs <bundle> [presses]
//! node-transport app  <node|bun> <stdio|uds|tcp> <json|msgpack> <bundle> [presses]
//! node-transport echo <node|bun> <stdio|uds|tcp> <json|msgpack> <commit.json> [presses]
//! ```
//!
//! `app` runs the bundle behind a socket `__rune` (peer.mjs), finds the counter's `increment`
//! button and presses it; `echo` answers every event with a fixed commit and no Effect.

use std::io::{BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use effect_rune::{Commit, Event, Hello, NodeId, Outbound};
use effect_rune_js::{EffectRuntime, Options, Script};
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize)]
#[serde(tag = "t", content = "v", rename_all = "lowercase")]
#[allow(dead_code)]
enum FromJs {
    Hello(Hello),
    Commit(Commit),
    Call {
        id: u32,
        name: String,
        args: serde_json::Value,
    },
    Cancel {
        id: u32,
    },
    Live {
        name: String,
        value: serde_json::Value,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "t", content = "v", rename_all = "lowercase")]
enum ToJs {
    Event(Event),
    Shutdown,
}

#[derive(Clone, Copy, PartialEq)]
enum Enc {
    Json,
    Msgpack,
}

struct Frame {
    msg: FromJs,
    bytes: usize,
    decode: Duration,
}

fn stats(label: &str, mut v: Vec<Duration>) {
    v.sort();
    let us = |d: Duration| d.as_secs_f64() * 1e6;
    let p = |q: f64| us(v[((v.len() as f64 - 1.0) * q).round() as usize]);
    println!(
        "{label}: n={} p50={:.0}µs p90={:.0}µs p99={:.0}µs max={:.0}µs",
        v.len(),
        p(0.5),
        p(0.9),
        p(0.99),
        us(*v.last().unwrap())
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("quickjs") => quickjs(
            PathBuf::from(&args[1]),
            args.get(2).map_or(500, |n| n.parse().unwrap()),
        ),
        Some(mode @ ("app" | "echo")) => child(
            mode,
            &args[1],
            &args[2],
            if args[3] == "json" {
                Enc::Json
            } else {
                Enc::Msgpack
            },
            PathBuf::from(&args[4]),
            args.get(5).map_or(500, |n| n.parse().unwrap()),
        ),
        _ => eprintln!("usage: see src/main.rs"),
    }
}

fn find_key(commits: &[Commit], key: &str) -> Option<NodeId> {
    commits
        .iter()
        .flat_map(|c| &c.upsert)
        .find(|r| r.key.as_deref() == Some(key))
        .map(|r| r.id)
}

fn quickjs(bundle: PathBuf, presses: usize) {
    let t0 = Instant::now();
    let (tx, rx) = mpsc::channel();
    let rt = EffectRuntime::start(Script::file(bundle), Options::default(), move |o| {
        let _ = tx.send((o, Instant::now()));
    });
    let mut mount = vec![];
    while find_key(&mount, "increment").is_none() {
        match rx.recv().unwrap() {
            (Outbound::Hello(_), at) => println!("hello: {:.1} ms", (at - t0).as_secs_f64() * 1e3),
            (Outbound::Commit(c), at) => {
                println!("first commit: {:.1} ms", (at - t0).as_secs_f64() * 1e3);
                mount.push(c)
            }
            (Outbound::Failed(e), _) => panic!("{e}"),
        }
    }
    let node = find_key(&mount, "increment").unwrap();
    let events = rt.events();
    let mut times = vec![];
    for i in 0..presses + 50 {
        let start = Instant::now();
        let id = events.send(node, "press", serde_json::Value::Null);
        loop {
            if let (Outbound::Commit(c), at) = rx.recv().unwrap()
                && c.replies_to == Some(id)
            {
                if i >= 50 {
                    times.push(at - start);
                }
                break;
            }
        }
    }
    stats("quickjs press→commit", times);
    rt.shutdown();
}

enum Conn {
    Stdio,
    Uds(UnixListener, PathBuf),
    Tcp(TcpListener),
}

fn child(mode: &str, runtime: &str, transport: &str, enc: Enc, file: PathBuf, presses: usize) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let conn = match transport {
        "stdio" => Conn::Stdio,
        "uds" => {
            let path = std::env::temp_dir().join(format!("er-spike-{}.sock", std::process::id()));
            let _ = std::fs::remove_file(&path);
            Conn::Uds(UnixListener::bind(&path).unwrap(), path)
        }
        _ => Conn::Tcp(TcpListener::bind("127.0.0.1:0").unwrap()),
    };
    let t_env = match &conn {
        Conn::Stdio => "stdio".to_owned(),
        Conn::Uds(_, p) => format!("uds:{}", p.display()),
        Conn::Tcp(l) => format!("tcp:{}", l.local_addr().unwrap().port()),
    };
    let t0 = Instant::now();
    let mut cmd = Command::new(runtime);
    cmd.arg(dir.join("peer.mjs"))
        .env("ER_TRANSPORT", &t_env)
        .env("ER_ENC", if enc == Enc::Json { "json" } else { "msgpack" })
        .env("ER_MODE", mode)
        .env(
            if mode == "app" {
                "ER_BUNDLE"
            } else {
                "ER_FIXTURE"
            },
            &file,
        )
        .stderr(Stdio::inherit());
    if matches!(conn, Conn::Stdio) {
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped());
    }
    let mut proc: Child = cmd.spawn().expect("spawn the JS runtime");
    let (reader, mut writer): (Box<dyn Read + Send>, Box<dyn Write + Send>) = match conn {
        Conn::Stdio => (
            Box::new(proc.stdout.take().unwrap()),
            Box::new(proc.stdin.take().unwrap()),
        ),
        Conn::Uds(l, path) => {
            let (s, _) = l.accept().unwrap();
            let _ = std::fs::remove_file(path);
            (Box::new(s.try_clone().unwrap()), Box::new(s))
        }
        Conn::Tcp(l) => {
            let (s, _): (TcpStream, _) = l.accept().unwrap();
            s.set_nodelay(true).unwrap();
            (Box::new(s.try_clone().unwrap()), Box::new(s))
        }
    };
    let (tx, rx) = mpsc::channel::<(Frame, Instant)>();
    std::thread::spawn(move || {
        let mut r = BufReader::with_capacity(1 << 16, reader);
        let mut head = [0u8; 4];
        let mut body = vec![];
        while r.read_exact(&mut head).is_ok() {
            body.resize(u32::from_le_bytes(head) as usize, 0);
            r.read_exact(&mut body).unwrap();
            let t = Instant::now();
            let msg: FromJs = match enc {
                Enc::Json => serde_json::from_slice(&body).unwrap(),
                Enc::Msgpack => rmp_serde::from_slice(&body).unwrap(),
            };
            let f = Frame {
                msg,
                bytes: body.len(),
                decode: t.elapsed(),
            };
            if tx.send((f, Instant::now())).is_err() {
                return;
            }
        }
    });
    let mut send = |m: &ToJs| {
        let body = match enc {
            Enc::Json => serde_json::to_vec(m).unwrap(),
            Enc::Msgpack => rmp_serde::to_vec_named(m).unwrap(),
        };
        let mut out = (body.len() as u32).to_le_bytes().to_vec();
        out.extend_from_slice(&body);
        writer.write_all(&out).unwrap();
        writer.flush().unwrap();
    };

    let mut mount = vec![];
    let node = if mode == "app" {
        while find_key(&mount, "increment").is_none() {
            let (f, at) = rx.recv().expect("the child closed the transport");
            match f.msg {
                FromJs::Hello(_) => println!("hello: {:.1} ms", (at - t0).as_secs_f64() * 1e3),
                FromJs::Commit(c) => {
                    println!(
                        "first commit: {:.1} ms ({} bytes, {} records, decode {:.0} µs)",
                        (at - t0).as_secs_f64() * 1e3,
                        f.bytes,
                        c.upsert.len(),
                        f.decode.as_secs_f64() * 1e6
                    );
                    mount.push(c);
                }
                other => println!("{other:?}"),
            }
        }
        find_key(&mount, "increment").unwrap()
    } else {
        let (f, at) = rx.recv().unwrap();
        println!(
            "hello: {:.1} ms ({:?})",
            (at - t0).as_secs_f64() * 1e3,
            f.msg
        );
        1
    };
    let mut times = vec![];
    let (mut bytes, mut decode) = (0, vec![]);
    for i in 0..presses + 50 {
        let id = i as u32 + 1;
        let start = Instant::now();
        send(&ToJs::Event(Event {
            id,
            node,
            name: "press".into(),
            payload: serde_json::Value::Null,
            rev: 0,
        }));
        loop {
            let (f, at) = rx.recv().unwrap();
            if let FromJs::Commit(c) = &f.msg
                && c.replies_to == Some(id)
            {
                if i >= 50 {
                    times.push(at - start);
                    decode.push(f.decode);
                    bytes = f.bytes;
                }
                if i == 50 && mode == "app" {
                    let out = dir.join("out/press-commit.json");
                    std::fs::write(&out, serde_json::to_vec(c).unwrap()).unwrap();
                    if let Some(m) = mount.first() {
                        std::fs::write(
                            dir.join("out/mount-commit.json"),
                            serde_json::to_vec(m).unwrap(),
                        )
                        .unwrap();
                    }
                }
                break;
            }
        }
    }
    println!("reply commit: {bytes} bytes");
    stats(&format!("{mode} {runtime} {transport} press→commit"), times);
    stats("  of which Rust decode", decode);
    send(&ToJs::Shutdown);
    let _ = proc.wait();
}
