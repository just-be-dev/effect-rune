//! The M3 demo: `app.ts` (an `@effect/ui` story feed) rendered by Rune, with the stories served
//! by host functions in this crate. The TS is bundled by `build.rs` and runs on the `effect-js`
//! thread; `fetchStories` and `fetchLatest` run on threads of their own, as a network client
//! would, and their results settle the script's Effects.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use effect_rune::{EffectView, Registry};
use effect_rune_js::{EffectRuntime, HostFunctions, Options, Script};
use rune::{App, AppSpec, Cx, El};
use serde::{Deserialize, Serialize};

/// The bundled `main.ts`.
pub const BUNDLE: &[u8] = include_bytes!(env!("FEED_BUNDLE"));

pub fn script() -> Script {
    Script::bytes("feed.js", BUNDLE)
}

/// The topics after "All", in `app.ts`'s order.
pub const TOPICS: [&str; 7] = [
    "Rust",
    "Effect",
    "UI",
    "Graphics",
    "Compilers",
    "Databases",
    "Networking",
];

/// Stories per page.
pub const PAGE: usize = 20;

/// The newest story when the app starts; `fetchLatest` finds ones after it.
pub const NEWEST: u64 = 10_000;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Story {
    pub id: u64,
    pub title: String,
    pub topic: String,
    pub by: String,
    pub score: u32,
}

const OPENERS: [&str; 8] = [
    "Show HN:",
    "Ask HN:",
    "Notes on",
    "Why",
    "How we built",
    "A deep dive into",
    "Lessons from",
    "The case for",
];
const SUBJECTS: [&str; 10] = [
    "zero-copy parsing",
    "incremental layout",
    "structured concurrency",
    "a 40-line allocator",
    "typed effects",
    "GPU text rendering",
    "lock-free queues",
    "query planners",
    "retained-mode UI",
    "QUIC in production",
];
const AUTHORS: [&str; 6] = ["ada", "grace", "linus", "barbara", "ken", "radia"];

/// The story with id `id`: the same every time, so tests can name what they expect.
pub fn story(id: u64) -> Story {
    let i = id as usize;
    Story {
        id,
        title: format!(
            "{} {} ({id})",
            OPENERS[i % OPENERS.len()],
            SUBJECTS[(i / 3) % SUBJECTS.len()]
        ),
        topic: TOPICS[i % TOPICS.len()].to_owned(),
        by: AUTHORS[(i / 7) % AUTHORS.len()].to_owned(),
        score: ((id * 37) % 300) as u32,
    }
}

fn matches(id: u64, topic: Option<&str>) -> bool {
    topic.is_none_or(|t| TOPICS[id as usize % TOPICS.len()] == t)
}

/// Page `page` of `topic`'s stories (all with `None`), newest first, from [`NEWEST`] down.
pub fn page(topic: Option<&str>, page: usize) -> Vec<Story> {
    (1..=NEWEST)
        .rev()
        .filter(|&id| matches(id, topic))
        .skip(page * PAGE)
        .take(PAGE)
        .map(story)
        .collect()
}

/// The backend the host functions talk to: latency, and a switch that makes calls fail.
#[derive(Clone)]
pub struct Backend {
    latency_ms: Arc<AtomicU64>,
    offline: Arc<AtomicBool>,
    newest: Arc<AtomicU64>,
}

impl Backend {
    pub fn new(latency: Duration) -> Self {
        Backend {
            latency_ms: Arc::new(AtomicU64::new(latency.as_millis() as u64)),
            offline: Arc::new(AtomicBool::new(false)),
            newest: Arc::new(AtomicU64::new(NEWEST)),
        }
    }

    /// While offline, every call fails with "offline".
    pub fn set_offline(&self, on: bool) {
        self.offline.store(on, Ordering::SeqCst);
    }

    fn wait(&self) -> Result<(), String> {
        std::thread::sleep(Duration::from_millis(
            self.latency_ms.load(Ordering::SeqCst),
        ));
        if self.offline.load(Ordering::SeqCst) {
            Err("offline: could not reach the feed".to_owned())
        } else {
            Ok(())
        }
    }

    /// `fetchStories` and `fetchLatest`, as `app.ts` declares them.
    pub fn host(&self) -> HostFunctions {
        #[derive(Deserialize)]
        struct Query {
            topic: Option<String>,
            page: usize,
        }
        #[derive(Deserialize)]
        struct After {
            after: u64,
            topic: Option<String>,
        }
        let (b1, b2) = (self.clone(), self.clone());
        HostFunctions::new()
            .add_blocking("fetchStories", move |q: Query| {
                b1.wait()?;
                Ok::<_, String>(page(q.topic.as_deref(), q.page))
            })
            .add_blocking("fetchLatest", move |a: After| {
                b2.wait()?;
                // A story newer than anything served yet, in the topic asked for.
                let mut id = b2.newest.load(Ordering::SeqCst).max(a.after) + 1;
                while !matches(id, a.topic.as_deref()) {
                    id += 1;
                }
                b2.newest.fetch_max(id, Ordering::SeqCst);
                Ok::<_, String>(story(id))
            })
    }
}

pub struct State {
    pub fx: EffectView<State>,
    /// The script's thread; taken and shut down when the app quits.
    pub js: Option<EffectRuntime>,
}

impl State {
    pub fn new() -> Self {
        State {
            // The reader lets the story list build only the rows in view (section 4.6).
            fx: EffectView::new(Registry::kit(), |s: &mut State| &mut s.fx).with_reader(|s| &s.fx),
            js: None,
        }
    }
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    s.fx.view(cx)
}

/// The options the app runs the script with: `backend`'s host functions.
pub fn options(backend: &Backend) -> Options {
    Options {
        host: backend.host(),
        ..Options::default()
    }
}

/// The window, with the script started and torn down with the app.
pub fn app() -> App<State> {
    let spec = AppSpec::new("Effect Rune feed", (900.0, 640.0), State::new, view);
    let app = App::new(spec);
    let handle = app.handle();
    let backend = Backend::new(Duration::from_millis(350));
    app.init(move || {
        let mut s = State::new();
        s.js = Some(EffectRuntime::spawn_with_options(
            script(),
            options(&backend),
            handle,
            |s| &mut s.fx,
        ));
        s
    })
    // Runs the app's finalizers (its `@effect/ui` scope) before the process ends.
    .on_quit(|s, _| {
        if let Some(js) = s.js.take() {
            js.shutdown();
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_newest_first_and_filtered() {
        let all = page(None, 0);
        assert_eq!(all.len(), PAGE);
        assert_eq!(all[0].id, NEWEST);
        assert_eq!(page(None, 1)[0].id, NEWEST - PAGE as u64);
        let rust = page(Some("Rust"), 0);
        assert!(rust.iter().all(|s| s.topic == "Rust"));
        assert!(rust.windows(2).all(|w| w[0].id > w[1].id));
    }
}
