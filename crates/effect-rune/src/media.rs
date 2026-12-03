//! Images for `kit.image` and Markdown's `![alt](src)` (docs/DESIGN.md section 4.5): one
//! process-wide `ImageCache`, the sources it resolves, and the epoch views rebuild by when a
//! picture arrives.
//!
//! A source is a path (relative to the working directory), a `file:` URL, a `data:` URL
//! (base64 or percent-encoded), or an `http(s):` URL. On web the browser fetches URLs; on
//! native, with the `http` feature, a background thread does (the runner and the examples turn
//! it on); without it a remote URL fails with a message saying so.
//!
//! Decoding happens on Rune's decoder threads. When a picture lands, the cache's waker bumps
//! [`epoch`] and wakes the app ([`set_waker`]): views whose registrations are
//! [`media`](crate::Registration::media) fold the epoch into their memo versions and build
//! again, now with the picture.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use base64::Engine;
use rune::{Image, ImageCache, Waker};

static EPOCH: AtomicU64 = AtomicU64::new(0);
static WAKER: Mutex<Option<Waker>> = Mutex::new(None);

/// Bumped each time an image finishes (decoded or failed) or a fetch lands.
pub fn epoch() -> u64 {
    EPOCH.load(Ordering::Acquire)
}

/// Where the cache wakes the app when a picture lands: `AppHandle::wake` of the window showing
/// it. `EffectRuntime::spawn` sets it; an app with its own loop can set it too. The last call
/// wins.
pub fn set_waker(waker: Waker) {
    *WAKER.lock().unwrap_or_else(|e| e.into_inner()) = Some(waker);
}

fn wake() {
    EPOCH.fetch_add(1, Ordering::AcqRel);
    let w = WAKER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    if let Some(w) = w {
        w();
    }
}

/// The process's image cache. Its waker forwards to [`set_waker`]'s.
pub fn cache() -> &'static ImageCache {
    static CACHE: OnceLock<ImageCache> = OnceLock::new();
    CACHE.get_or_init(|| ImageCache::new(Arc::new(wake)))
}

/// What a source resolves to right now.
#[derive(Clone, Debug)]
pub enum Resolved {
    /// Still on its way: being fetched or decoded.
    Pending,
    Ready(Image),
    /// Will never show: the message says why.
    Failed(Failure),
}

/// Why an image did not load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub message: String,
    /// The file or URL was not there (a 404, a missing path), as opposed to bad bytes.
    pub not_found: bool,
}

/// Resolves `src`, starting its load if this is the first ask. `size_pt` is the width it
/// draws at, for SVG rasterization (raster formats ignore it).
pub fn resolve(src: &str, size_pt: f32) -> Resolved {
    let src = src.trim();
    if src.is_empty() {
        return Resolved::Failed(Failure {
            message: "no image source".into(),
            not_found: true,
        });
    }
    // The cache keeps a decode only while a handle lives, and a pending image has no element
    // drawing it yet: hold every image asked for, or a pending one would be dropped and asked
    // for again on each build.
    static HELD: OnceLock<Mutex<HashMap<u64, Image>>> = OnceLock::new();
    let id = {
        use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
        BuildHasherDefault::<DefaultHasher>::default().hash_one((src, size_pt.to_bits()))
    };
    let held = HELD.get_or_init(Default::default);
    if let Some(image) = held.lock().unwrap_or_else(|e| e.into_inner()).get(&id) {
        return of_image(image.clone());
    }
    let image = match load(src, size_pt) {
        Ok(image) => image,
        Err(r) => return r,
    };
    let mut held = held.lock().unwrap_or_else(|e| e.into_inner());
    // Bounded: an image still shown keeps its decode through its element, so dropping the
    // handles here costs at most a lookup.
    if held.len() >= 1024 {
        held.clear();
    }
    held.insert(id, image.clone());
    of_image(image)
}

fn load(src: &str, size_pt: f32) -> Result<Image, Resolved> {
    Ok(if let Some(data) = src.strip_prefix("data:") {
        match data_url(data) {
            Ok((bytes, mime)) => match mime {
                Some(m) => cache().load_mime(bytes, &m, size_pt, SCALE),
                None => cache().load(bytes),
            },
            Err(message) => {
                return Err(Resolved::Failed(Failure {
                    message,
                    not_found: false,
                }));
            }
        }
    } else if is_remote(src) {
        remote(src)?
    } else {
        // A path or `file:` URL; `ImageCache::url` reads it on a decoder thread.
        cache().url(src, size_pt, SCALE)
    })
}

/// The scale SVGs rasterize at: views build before they know the window's, so take a Retina
/// display's (a little soft at 3x, never blurry at 2x or 1x).
const SCALE: f32 = 2.0;

fn of_image(image: Image) -> Resolved {
    if !image.is_ready() {
        return Resolved::Pending;
    }
    match image.error() {
        None => Resolved::Ready(image),
        Some(e) => Resolved::Failed(Failure {
            message: e.0.clone(),
            not_found: image.is_not_found(),
        }),
    }
}

fn is_remote(src: &str) -> bool {
    let lower = src.get(..8).unwrap_or(src).to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// Decodes the part of a `data:` URL after the scheme: `[<mime>][;base64],<data>`.
pub(crate) fn data_url(rest: &str) -> Result<(Vec<u8>, Option<String>), String> {
    let (meta, data) = rest
        .split_once(',')
        .ok_or_else(|| "a data: URL needs a comma before its data".to_owned())?;
    let mut parts = meta.split(';');
    let mime = parts
        .next()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_ascii_lowercase);
    let base64 = parts.any(|p| p.trim().eq_ignore_ascii_case("base64"));
    let bytes = if base64 {
        use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
        const B64: GeneralPurpose = GeneralPurpose::new(
            &base64::alphabet::STANDARD,
            GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
        );
        let clean: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
        B64.decode(clean)
            .map_err(|e| format!("bad base64 in data: URL: {e}"))?
    } else {
        percent_decode(data)
    };
    Ok((bytes, mime))
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(byte) = b
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok())
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(byte);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    out
}

/// Remote images on web: the browser fetches and decodes them.
#[cfg(target_arch = "wasm32")]
fn remote(src: &str) -> Result<Image, Resolved> {
    Ok(cache().url(src, 0.0, SCALE))
}

/// Remote images on native: fetched once per URL on a background thread, then decoded from
/// their bytes. A URL that failed stays failed for the process's life.
#[cfg(not(target_arch = "wasm32"))]
fn remote(src: &str) -> Result<Image, Resolved> {
    enum Fetch {
        Pending,
        Done(Arc<[u8]>, Option<String>),
        Failed(Failure),
    }
    static FETCHES: OnceLock<Mutex<HashMap<String, Fetch>>> = OnceLock::new();
    let fetches = FETCHES.get_or_init(Default::default);
    let mut map = fetches.lock().unwrap_or_else(|e| e.into_inner());
    match map.get(src) {
        Some(Fetch::Pending) => Err(Resolved::Pending),
        Some(Fetch::Failed(f)) => Err(Resolved::Failed(f.clone())),
        Some(Fetch::Done(bytes, mime)) => Ok(match mime {
            Some(m) => cache().load_mime(bytes.clone(), m, 0.0, SCALE),
            None => cache().load(bytes.clone()),
        }),
        None => {
            map.insert(src.to_owned(), Fetch::Pending);
            let url = src.to_owned();
            let spawned = std::thread::Builder::new()
                .name("effect-rune-image".into())
                .spawn(move || {
                    let done = match fetch(&url) {
                        Ok((bytes, mime)) => Fetch::Done(bytes.into(), mime),
                        Err(f) => Fetch::Failed(f),
                    };
                    fetches
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .insert(url, done);
                    wake();
                });
            if let Err(e) = spawned {
                let f = Failure {
                    message: format!("could not start the image fetch: {e}"),
                    not_found: false,
                };
                map.insert(src.to_owned(), Fetch::Failed(f.clone()));
                return Err(Resolved::Failed(f));
            }
            Err(Resolved::Pending)
        }
    }
}

/// Images bigger than this are refused rather than read into memory.
#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
const MAX_REMOTE_BYTES: u64 = 64 * 1024 * 1024;

#[cfg(all(not(target_arch = "wasm32"), feature = "http"))]
fn fetch(url: &str) -> Result<(Vec<u8>, Option<String>), Failure> {
    let failed = |message: String| Failure {
        message,
        not_found: false,
    };
    let config = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(30)))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut res = agent.get(url).call().map_err(|e| failed(e.to_string()))?;
    let status = res.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(Failure {
            message: format!("HTTP {status} for {url}"),
            not_found: status == 404 || status == 410,
        });
    }
    let mime = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(|v| v.split(';').next().unwrap_or(v).trim().to_ascii_lowercase())
        .filter(|m| m.starts_with("image/"));
    let bytes = res
        .body_mut()
        .with_config()
        .limit(MAX_REMOTE_BYTES)
        .read_to_vec()
        .map_err(|e| failed(e.to_string()))?;
    Ok((bytes, mime))
}

#[cfg(all(not(target_arch = "wasm32"), not(feature = "http")))]
fn fetch(url: &str) -> Result<(Vec<u8>, Option<String>), Failure> {
    Err(Failure {
        message: format!(
            "{url}: remote images need effect-rune's `http` feature (the runner has it)"
        ),
        not_found: false,
    })
}

/// Events a build reports once per node and value: `kit.image`'s `load`/`error` and
/// `kit.mermaid`'s `error`. Returns true the first time `node` reports `value` (a hash of what
/// it saw), false after; a node that reports something else reports again.
pub(crate) fn first_report(node: &str, value: u64) -> bool {
    thread_local! {
        static SEEN: std::cell::RefCell<HashMap<Arc<str>, u64>> = Default::default();
    }
    SEEN.with_borrow_mut(|seen| {
        if seen.get(node) == Some(&value) {
            return false;
        }
        // Bounded: a forgotten node at worst reports its state again.
        if seen.len() > 4096 {
            seen.clear();
        }
        seen.insert(node.into(), value);
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_urls_decode() {
        let (b, m) = data_url("image/png;base64,aGVsbG8=").unwrap();
        assert_eq!(b, b"hello");
        assert_eq!(m.as_deref(), Some("image/png"));
        let (b, _) = data_url(";base64,aGVsbG8").unwrap();
        assert_eq!(b, b"hello", "padding is optional");
        let (b, m) = data_url("image/svg+xml,%3Csvg%3E").unwrap();
        assert_eq!(b, b"<svg>");
        assert_eq!(m.as_deref(), Some("image/svg+xml"));
        assert!(data_url("no-comma").is_err());
        assert!(data_url("image/png;base64,!!!").is_err());
    }

    #[test]
    fn reports_once_per_value() {
        assert!(first_report("n1", 1));
        assert!(!first_report("n1", 1));
        assert!(first_report("n1", 2));
        assert!(first_report("n2", 1));
    }

    #[test]
    fn sources_resolve() {
        assert!(matches!(resolve("", 0.0), Resolved::Failed(f) if f.not_found));
        assert!(matches!(
            resolve("data:image/png,not-an-image", 0.0),
            Resolved::Pending | Resolved::Failed(_)
        ));
        let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            match resolve(png, 0.0) {
                Resolved::Ready(img) => {
                    assert_eq!(img.size(), Some([1, 1]));
                    break;
                }
                Resolved::Failed(f) => panic!("1x1 PNG failed: {}", f.message),
                Resolved::Pending => {
                    assert!(std::time::Instant::now() < deadline, "PNG never decoded");
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        }
        let missing = "/definitely/not/here.png";
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            match resolve(missing, 0.0) {
                Resolved::Failed(f) => {
                    assert!(f.not_found, "{}", f.message);
                    break;
                }
                Resolved::Ready(_) => panic!("a missing file loaded"),
                Resolved::Pending => {
                    assert!(std::time::Instant::now() < deadline, "never failed");
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        }
    }
}
