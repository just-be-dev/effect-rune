//! [`EffectRuntime`]: runs an `effect/ui` bundle in QuickJS on its own `effect-js` thread and
//! feeds the [`EffectView`] in a Rune app's state (docs/DESIGN.md sections 2 and 3.4).
//!
//! The thread owns the QuickJS runtime (it is `!Send`) and runs one loop: settle microtasks and
//! due timers, post what the adapter committed, then block on the inbox until the next timer or
//! input event. The UI thread never runs JS.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use effect_rune::{Commit, EffectView, Event, EventSender, Hello, Lives, Outbound};
use rquickjs::{
    CaughtError, Context, Ctx, Exception, Function, Object, Promise, Runtime, Value,
    context::EvalOptions, promise::PromiseState,
};
use rune::AppHandle;

mod host;
mod sourcemap;
mod store;
mod stream;
#[cfg(feature = "testing")]
pub mod testing;

pub use host::{HostFunctions, HostResult, running_host_threads};
pub use store::LiveStore;
pub use stream::{Buffer, Closed, Strategy, StreamSink};

const PRELUDE: &str = include_str!("prelude.js");
/// `URL`, `URLSearchParams`, `AbortController` for Effect's HTTP client.
const WEB: &str = include_str!("web.js");

/// The bundle to run: one IIFE as `effect-rune bundle` writes it, or the parts of a dev bundle
/// (`vendor.js` then `app.js`, which a hot reload evaluates again alone). Each part may carry a
/// source map, which turns its positions in errors and `console` lines back into the sources'.
#[derive(Clone)]
pub struct Script {
    parts: Vec<Part>,
}

#[derive(Clone)]
struct Part {
    name: String,
    source: Source,
    map: Option<Source>,
}

#[derive(Clone)]
enum Source {
    Bytes(Cow<'static, [u8]>),
    File(PathBuf),
}

impl Source {
    fn load(&self) -> Result<Vec<u8>, String> {
        match self {
            Source::Bytes(b) => Ok(b.to_vec()),
            Source::File(p) => {
                std::fs::read(p).map_err(|e| format!("reading {}: {e}", p.display()))
            }
        }
    }
}

impl Script {
    /// A bundle compiled into the binary (`include_bytes!` of `effect-rune-build`'s output).
    pub fn bytes(name: impl Into<String>, source: impl Into<Cow<'static, [u8]>>) -> Self {
        Script {
            parts: vec![Part {
                name: name.into(),
                source: Source::Bytes(source.into()),
                map: None,
            }],
        }
    }

    /// A bundle read from disk when the thread starts, with `<path>.map` as its source map when
    /// that file exists.
    pub fn file(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let mut map = path.clone().into_os_string();
        map.push(".map");
        let map = PathBuf::from(map);
        Script {
            parts: vec![Part {
                name: path.display().to_string(),
                map: map.exists().then_some(Source::File(map)),
                source: Source::File(path),
            }],
        }
    }

    /// Sets the source map of the last part.
    pub fn with_source_map(mut self, map: impl Into<Cow<'static, [u8]>>) -> Self {
        if let Some(p) = self.parts.last_mut() {
            p.map = Some(Source::Bytes(map.into()));
        }
        self
    }

    /// This script, then `next`'s parts, in one global scope.
    pub fn then(mut self, next: Script) -> Self {
        self.parts.extend(next.parts);
        self
    }

    /// The name of the first part, as errors show it.
    pub fn name(&self) -> &str {
        self.parts.first().map_or("", |p| p.name.as_str())
    }
}

/// Severity of a `console` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

impl Level {
    fn parse(s: &str) -> Level {
        match s {
            "debug" => Level::Debug,
            "warn" => Level::Warn,
            "error" => Level::Error,
            _ => Level::Info,
        }
    }
}

/// Where `console.*` goes.
pub type LogSink = Arc<dyn Fn(Level, &str) + Send + Sync>;

/// Limits and hooks for one runtime.
#[derive(Clone)]
pub struct Options {
    /// QuickJS heap limit (`Runtime::set_memory_limit`).
    pub memory_limit: usize,
    /// How long one event dispatch or timer callback, with the microtasks it queues, may run
    /// before it is interrupted. The view keeps its last good commit.
    pub time_limit: Duration,
    /// The same budget for evaluating the bundle and its first mount.
    pub startup_limit: Duration,
    /// How long teardown waits for the app's async finalizers.
    pub shutdown_timeout: Duration,
    /// `console.*`; stderr by default.
    pub log: LogSink,
    /// The async Rust functions the script may call (`RuneHostFn.call`).
    pub host: HostFunctions,
    /// Mount with `effect/ui`'s hot hook (`RuneApp.run`'s `hot` default), for
    /// [`Reloader::hot`]. `effect-rune run --watch` sets it.
    pub hot: bool,
    /// Experimental: the snapshots the script reads and writes synchronously (`__rune.store`,
    /// `LiveStore` in TS). Hand the same store to the next runtime and it starts from them.
    pub store: LiveStore,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            memory_limit: 64 << 20,
            time_limit: Duration::from_millis(250),
            startup_limit: Duration::from_secs(10),
            shutdown_timeout: Duration::from_secs(2),
            log: Arc::new(|level, msg| {
                let tag = match level {
                    Level::Debug => "debug",
                    Level::Info => "info",
                    Level::Warn => "warn",
                    Level::Error => "error",
                };
                eprintln!("[js {tag}] {msg}");
            }),
            host: HostFunctions::default(),
            hot: false,
            store: LiveStore::default(),
        }
    }
}

impl fmt::Debug for Options {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Options")
            .field("memory_limit", &self.memory_limit)
            .field("time_limit", &self.time_limit)
            .field("startup_limit", &self.startup_limit)
            .field("shutdown_timeout", &self.shutdown_timeout)
            .field("host", &self.host)
            .field("hot", &self.hot)
            .field("store", &self.store)
            .finish_non_exhaustive()
    }
}

enum In {
    Event(Event),
    /// A host function's call settled.
    Reply(u32, HostResult),
    /// A host stream the script waits on has values (or ended).
    StreamWake(u32),
    /// Evaluate these parts again and swap their components in ([`Reloader::hot`]).
    Reload(Script, mpsc::Sender<Result<bool, String>>),
    Shutdown,
}

/// Sends a running script new code (`effect-rune run --watch`). Cheap to clone; usable from any
/// thread.
#[derive(Clone)]
pub struct Reloader {
    inbox: mpsc::Sender<In>,
}

impl Reloader {
    /// Evaluates `app` (the app part of a dev bundle, whose vendor part is already loaded) in the
    /// running script and swaps its components through `effect/ui`'s hot hook, keeping their
    /// Models. `Ok(true)` when every change swapped; `Ok(false)` when it needs a full reload (a
    /// component's Model schema or structure changed, the app is not mounted with `hot`); `Err`
    /// when the new code threw or the script is gone. Blocks until the `effect-js` thread
    /// answers.
    pub fn hot(&self, app: Script) -> Result<bool, String> {
        let (tx, rx) = mpsc::channel();
        self.inbox
            .send(In::Reload(app, tx))
            .map_err(|_| "the script has stopped".to_owned())?;
        rx.recv_timeout(Duration::from_secs(30))
            .map_err(|_| "the script did not answer the reload".to_owned())?
    }
}

/// The `effect-js` thread. Dropping it shuts the script down: the adapter's scope closes (with
/// async finalizers, up to [`Options::shutdown_timeout`]) and the thread exits.
pub struct EffectRuntime {
    inbox: mpsc::Sender<In>,
    events: EventSender,
    lives: Lives,
    thread: Option<JoinHandle<()>>,
}

impl EffectRuntime {
    /// Starts `script` for the `EffectView` that `lens` finds in the app's state. Its first
    /// `update` connects the view's events; every commit is applied in an `update`.
    pub fn spawn<S: 'static>(
        script: Script,
        handle: AppHandle<S>,
        lens: fn(&mut S) -> &mut EffectView<S>,
    ) -> Self {
        Self::spawn_with_options(script, Options::default(), handle, lens)
    }

    /// [`spawn`](Self::spawn) with limits and a log sink.
    pub fn spawn_with_options<S: 'static>(
        script: Script,
        options: Options,
        handle: AppHandle<S>,
        lens: fn(&mut S) -> &mut EffectView<S>,
    ) -> Self {
        // Pictures (`kit.image`, Markdown images) rebuild this window when they land: an empty
        // update, since `wake` alone only polls; the build folds `media::epoch` into versions.
        let w = handle.clone();
        effect_rune::media::set_waker(std::sync::Arc::new(move || w.update(|_, _| {})));
        let h = handle.clone();
        let runtime = Self::start(script, options, move |msg| {
            h.update(move |s, tx| lens(s).receive(msg, tx));
        });
        let events = runtime.events();
        let lives = runtime.lives();
        handle.update(move |s, _| {
            let view = lens(s);
            view.connect(events);
            view.connect_lives(lives);
        });
        runtime
    }

    /// Starts `script` and hands everything it sends to `sink`, on the `effect-js` thread. For a
    /// transport other than `AppHandle` (a headless test, another window system).
    pub fn start(
        script: Script,
        options: Options,
        sink: impl FnMut(Outbound) + Send + 'static,
    ) -> Self {
        let (inbox, rx) = mpsc::channel();
        let tx = inbox.clone();
        let events = EventSender::new(move |e| {
            // A closed inbox means the script is gone; the event has nowhere to go.
            let _ = tx.send(In::Event(e));
        });
        let lives = Lives::new();
        let shared = Shared {
            inbox: inbox.clone(),
            lives: lives.clone(),
        };
        let thread = std::thread::Builder::new()
            .name("effect-js".into())
            .stack_size(STACK)
            .spawn(move || js_thread(script, options, shared, rx, sink))
            .expect("spawn the effect-js thread");
        EffectRuntime {
            inbox,
            events,
            lives,
            thread: Some(thread),
        }
    }

    /// Where input events go; `EffectView::connect` takes it.
    pub fn events(&self) -> EventSender {
        self.events.clone()
    }

    /// The `Live` values the script sets; `EffectView::connect_lives` takes it.
    pub fn lives(&self) -> Lives {
        self.lives.clone()
    }

    /// Hot reloads for this script.
    pub fn reloader(&self) -> Reloader {
        Reloader {
            inbox: self.inbox.clone(),
        }
    }

    /// Closes the script's scope, waits for its finalizers and joins the thread.
    pub fn shutdown(mut self) {
        self.stop();
    }

    fn stop(&mut self) {
        let _ = self.inbox.send(In::Shutdown);
        if let Some(t) = self.thread.take()
            && t.join().is_err()
        {
            eprintln!("effect-rune: the effect-js thread panicked");
        }
    }
}

impl Drop for EffectRuntime {
    fn drop(&mut self) {
        self.stop();
    }
}

const STACK: usize = 8 << 20;

/// What the `effect-js` thread shares with the rest of the app.
struct Shared {
    /// Host function threads answer here.
    inbox: mpsc::Sender<In>,
    lives: Lives,
}

/// Host function calls in flight, by the script's call id.
type Calls = Rc<RefCell<HashMap<u32, Arc<host::Running>>>>;

/// Open host streams, by the script's stream id: the buffer and the producer's thread.
type Streams = Rc<RefCell<HashMap<u32, (Arc<stream::Channel>, Arc<host::Running>)>>>;

/// The `effect-js` thread's state, all of it `!Send` and living on that thread.
struct Js<F> {
    rt: Runtime,
    ctx: Context,
    start: Instant,
    deadline: Rc<Cell<Option<Instant>>>,
    out: Rc<RefCell<Vec<Outbound>>>,
    calls: Calls,
    streams: Streams,
    options: Options,
    sink: F,
    last_seq: u64,
}

fn js_thread(
    script: Script,
    options: Options,
    shared: Shared,
    rx: mpsc::Receiver<In>,
    sink: impl FnMut(Outbound) + Send + 'static,
) {
    let drain = |rx: &mpsc::Receiver<In>| loop {
        match rx.recv() {
            Ok(In::Event(_) | In::Reply(..) | In::StreamWake(_)) => {}
            Ok(In::Reload(_, done)) => {
                let _ = done.send(Err("the script is not running".into()));
            }
            Ok(In::Shutdown) | Err(_) => return,
        }
    };
    // `new` reports its own failure through the sink.
    let Ok(mut js) = Js::new(options, sink) else {
        drain(&rx);
        return;
    };
    if !js.boot(&script, shared) {
        // Keep the thread until shutdown so events sent meanwhile are dropped quietly.
        drain(&rx);
        return;
    }
    loop {
        let next = js.settle();
        js.flush(None);
        let msg = match next {
            Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(m) => m,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => In::Shutdown,
            },
            None => rx.recv().unwrap_or(In::Shutdown),
        };
        match msg {
            In::Event(e) => {
                let id = e.id;
                js.dispatch(e);
                js.settle();
                js.flush(Some(id));
            }
            In::Reply(call, result) => js.reply(call, result),
            In::StreamWake(id) => js.wake_stream(id),
            In::Reload(app, done) => {
                let r = js.reload(&app);
                let _ = done.send(r);
            }
            In::Shutdown => {
                js.close();
                return;
            }
        }
    }
}

impl<F: FnMut(Outbound)> Js<F> {
    fn new(options: Options, mut sink: F) -> Result<Self, ()> {
        let built = (|| -> rquickjs::Result<(Runtime, Context)> {
            let rt = Runtime::new()?;
            rt.set_memory_limit(options.memory_limit);
            rt.set_max_stack_size(STACK - (1 << 20));
            let ctx = Context::full(&rt)?;
            Ok((rt, ctx))
        })();
        let (rt, ctx) = match built {
            Ok(v) => v,
            Err(e) => {
                sink(Outbound::Failed(format!("starting QuickJS: {e}")));
                return Err(());
            }
        };
        let deadline: Rc<Cell<Option<Instant>>> = Rc::default();
        let d = deadline.clone();
        rt.set_interrupt_handler(Some(Box::new(move || {
            d.get().is_some_and(|at| Instant::now() > at)
        })));
        Ok(Js {
            rt,
            ctx,
            start: Instant::now(),
            deadline,
            out: Rc::default(),
            calls: Rc::default(),
            streams: Rc::default(),
            options,
            sink,
            last_seq: 0,
        })
    }

    fn now_ms(&self) -> f64 {
        self.start.elapsed().as_secs_f64() * 1000.0
    }

    /// Installs the host functions and the prelude, then runs the bundle. False when it threw.
    fn boot(&mut self, script: &Script, shared: Shared) -> bool {
        let parts = match load(script) {
            Ok(s) => s,
            Err(e) => {
                (self.sink)(Outbound::Failed(e));
                return false;
            }
        };
        let start = self.start;
        let log = self.options.log.clone();
        let out = self.out.clone();
        let calls = self.calls.clone();
        let streams = self.streams.clone();
        let fns = self.options.host.clone();
        let hot_mount = self.options.hot;
        let store = self.options.store.clone();
        self.arm(self.options.startup_limit);
        let result = self.ctx.with(|ctx| -> Result<(), String> {
            let host = || -> rquickjs::Result<()> {
                let g = ctx.globals();
                g.set(
                    "__log",
                    Function::new(ctx.clone(), move |level: String, msg: String| {
                        log(Level::parse(&level), &remapped(&msg))
                    })?,
                )?;
                g.set(
                    "__now",
                    Function::new(ctx.clone(), move || start.elapsed().as_secs_f64() * 1000.0)?,
                )?;
                let bridge = Object::new(ctx.clone())?;
                let o = out.clone();
                bridge.set(
                    "hello",
                    Function::new(ctx.clone(), move |ctx: Ctx<'_>, v: Value<'_>| {
                        let h: Hello = decode(&ctx, v, "Hello")?;
                        o.borrow_mut().push(Outbound::Hello(h));
                        Ok::<_, rquickjs::Error>(())
                    })?,
                )?;
                let o = out.clone();
                bridge.set(
                    "commit",
                    Function::new(ctx.clone(), move |ctx: Ctx<'_>, v: Value<'_>| {
                        let c: Commit = decode(&ctx, v, "Commit")?;
                        o.borrow_mut().push(Outbound::Commit(c));
                        Ok::<_, rquickjs::Error>(())
                    })?,
                )?;
                stream_bridge(&ctx, &bridge, &shared.inbox, &streams, &fns)?;
                let (inbox, c) = (shared.inbox.clone(), calls.clone());
                bridge.set(
                    "call",
                    Function::new(
                        ctx.clone(),
                        move |ctx: Ctx<'_>, name: String, id: u32, args: Value<'_>| {
                            let args: serde_json::Value = decode(&ctx, args, "host call")?;
                            let Some(fut) = fns.start(&name, args) else {
                                return Err(Exception::throw_reference(
                                    &ctx,
                                    &format!("effect-rune: no host function {name:?}"),
                                ));
                            };
                            let inbox = inbox.clone();
                            let running = host::spawn(&name, fut, move |r| {
                                let _ = inbox.send(In::Reply(id, r));
                            })
                            .map_err(|e| Exception::throw_internal(&ctx, &e))?;
                            c.borrow_mut().insert(id, running);
                            Ok::<_, rquickjs::Error>(())
                        },
                    )?,
                )?;
                let c = calls.clone();
                bridge.set(
                    "cancel",
                    Function::new(ctx.clone(), move |id: u32| {
                        if let Some(r) = c.borrow_mut().remove(&id) {
                            r.cancel();
                        }
                    })?,
                )?;
                let lives = shared.lives.clone();
                bridge.set(
                    "live",
                    Function::new(
                        ctx.clone(),
                        move |ctx: Ctx<'_>, name: String, v: Value<'_>| {
                            let set = if let Some(n) = v.as_number() {
                                lives.set_number(&name, n as f32)
                            } else if let Some(a) = v.as_array() {
                                let xy = (a.get::<f64>(0), a.get::<f64>(1));
                                match (a.len(), xy) {
                                    (2, (Ok(x), Ok(y))) => {
                                        lives.set_point(&name, [x as f32, y as f32])
                                    }
                                    _ => Err(format!("Live {name:?}: a point is [x, y]")),
                                }
                            } else {
                                Err(format!("Live {name:?}: set a number or [x, y]"))
                            };
                            set.map_err(|e| {
                                Exception::throw_type(&ctx, &format!("effect-rune: {e}"))
                            })
                        },
                    )?,
                )?;
                let s = store.clone();
                bridge.set(
                    "storeGet",
                    Function::new(ctx.clone(), move |key: String| s.get(&key))?,
                )?;
                let s = store.clone();
                bridge.set(
                    "storeSet",
                    Function::new(
                        ctx.clone(),
                        move |key: String, json: Option<String>| match json {
                            Some(j) => s.set(key, j),
                            None => {
                                s.remove(&key);
                            }
                        },
                    )?,
                )?;
                let s = store.clone();
                bridge.set("storeKeys", Function::new(ctx.clone(), move || s.keys())?)?;
                g.set("__rune_host", bridge)?;
                ctx.eval::<(), _>(PRELUDE)?;
                ctx.eval::<(), _>(WEB)?;
                let rune: Object = g.get("__rune")?;
                let hot: Object = rune.get("hot")?;
                hot.set("enabled", hot_mount)
            };
            host().map_err(|e| caught(&ctx, e))?;
            eval_parts(&ctx, parts)
        });
        if let Err(e) = result {
            self.disarm();
            (self.sink)(Outbound::Failed(e));
            return false;
        }
        // The first mount runs in the microtasks and timers the bundle queued.
        self.settle_with(self.options.startup_limit);
        self.disarm();
        true
    }

    /// Evaluates `app` again and swaps its components in (see [`Reloader::hot`]).
    fn reload(&mut self, app: &Script) -> Result<bool, String> {
        let parts = load(app)?;
        self.arm(self.options.startup_limit);
        let result = self.ctx.with(|ctx| -> Result<bool, String> {
            let hot = |method: &str| -> rquickjs::Result<Value<'_>> {
                let rune: Object = ctx.globals().get("__rune")?;
                let hot: Object = rune.get("hot")?;
                let f: Function = hot.get(method)?;
                f.call(())
            };
            hot("begin").map_err(|e| caught(&ctx, e))?;
            if let Err(e) = eval_parts(&ctx, parts) {
                let _ = hot("abort");
                return Err(e);
            }
            let swapped = hot("finish").map_err(|e| caught(&ctx, e))?;
            Ok(swapped.as_bool() == Some(true))
        });
        self.disarm();
        self.settle();
        self.flush(None);
        result
    }

    fn arm(&self, budget: Duration) {
        self.deadline.set(Some(Instant::now() + budget));
    }

    fn disarm(&self) {
        self.deadline.set(None);
    }

    /// Runs microtasks and due timers until neither is left; returns the next timer deadline.
    fn settle(&mut self) -> Option<Instant> {
        self.settle_with(self.options.time_limit)
    }

    fn settle_with(&mut self, budget: Duration) -> Option<Instant> {
        loop {
            self.arm(budget);
            self.drain_jobs();
            let now = self.now_ms();
            let next: f64 = self.ctx.with(|ctx| {
                let run = || -> rquickjs::Result<f64> {
                    let rune: Object = ctx.globals().get("__rune")?;
                    let run: Function = rune.get("runTimers")?;
                    run.call((now,))
                };
                run().unwrap_or_else(|e| {
                    let msg = caught(&ctx, e);
                    (self.options.log)(Level::Error, &format!("timer: {msg}"));
                    -1.0
                })
            });
            self.drain_jobs();
            self.disarm();
            if self.rt.is_job_pending() || (next >= 0.0 && next <= self.now_ms()) {
                continue;
            }
            return (next >= 0.0)
                .then(|| self.start + Duration::from_secs_f64(next.max(0.0) / 1000.0));
        }
    }

    fn drain_jobs(&mut self) {
        loop {
            let res = self.ctx.with(|ctx| match ctx.drain_jobs() {
                Ok(()) => None,
                Err(err) => Some(match err.into_value(&ctx) {
                    Ok(v) => show(&ctx, v),
                    Err(e) => e.to_string(),
                }),
            });
            match res {
                None => return,
                Some(msg) => (self.options.log)(Level::Error, &format!("uncaught in a job: {msg}")),
            }
        }
    }

    /// Calls the adapter's `__rune.dispatch(event)`.
    fn dispatch(&mut self, e: Event) {
        self.arm(self.options.time_limit);
        let log = self.options.log.clone();
        self.ctx.with(|ctx| {
            let call = || -> rquickjs::Result<()> {
                let rune: Object = ctx.globals().get("__rune")?;
                let Some(dispatch) = rune.get::<_, Option<Function>>("dispatch")? else {
                    return Ok(());
                };
                let ev = rquickjs_serde::to_value(ctx.clone(), &e)
                    .map_err(|err| Exception::throw_type(&ctx, &err.to_string()))?;
                dispatch.call::<_, ()>((ev,))
            };
            if let Err(err) = call() {
                log(
                    Level::Error,
                    &format!("dispatching {}: {}", e.name, caught(&ctx, err)),
                );
            }
        });
        self.disarm();
    }

    /// Settles host function call `id` through `__rune.settleCall(id, ok, value)`, unless it was
    /// cancelled, then runs what that queued and posts its commits.
    fn reply(&mut self, id: u32, result: HostResult) {
        if self.calls.borrow_mut().remove(&id).is_none() {
            return;
        }
        self.arm(self.options.time_limit);
        let log = self.options.log.clone();
        self.ctx.with(|ctx| {
            let call = || -> rquickjs::Result<()> {
                let rune: Object = ctx.globals().get("__rune")?;
                let settle: Function = rune.get("settleCall")?;
                let (ok, v) = match &result {
                    Ok(v) => (true, v),
                    Err(e) => (false, &serde_json::Value::String(e.clone())),
                };
                let v = rquickjs_serde::to_value(ctx.clone(), v)
                    .map_err(|err| Exception::throw_type(&ctx, &err.to_string()))?;
                settle.call::<_, ()>((id, ok, v))
            };
            if let Err(err) = call() {
                log(
                    Level::Error,
                    &format!("settling call {id}: {}", caught(&ctx, err)),
                );
            }
        });
        self.disarm();
        self.settle();
        self.flush(None);
    }

    /// Wakes the script's pull on stream `id` through `__rune.wakeStream(id)`, unless it was
    /// closed, then runs what that queued (the batch's items, through the Stream's consumers) and
    /// posts its commits.
    fn wake_stream(&mut self, id: u32) {
        if !self.streams.borrow().contains_key(&id) {
            return;
        }
        self.arm(self.options.time_limit);
        let log = self.options.log.clone();
        self.ctx.with(|ctx| {
            let call = || -> rquickjs::Result<()> {
                let rune: Object = ctx.globals().get("__rune")?;
                let wake: Function = rune.get("wakeStream")?;
                wake.call::<_, ()>((id,))
            };
            if let Err(err) = call() {
                log(
                    Level::Error,
                    &format!("waking stream {id}: {}", caught(&ctx, err)),
                );
            }
        });
        self.disarm();
        self.settle();
        self.flush(None);
    }

    /// Posts what the adapter sent since the last flush. After an input event, a turn that
    /// committed nothing still answers it with an empty commit so the held frame is released.
    fn flush(&mut self, replying_to: Option<u32>) {
        let out = std::mem::take(&mut *self.out.borrow_mut());
        let mut answered = false;
        for msg in out {
            if let Outbound::Commit(c) = &msg {
                self.last_seq = c.seq;
                answered = true;
            }
            (self.sink)(msg);
        }
        if let (Some(id), false) = (replying_to, answered) {
            (self.sink)(Outbound::Commit(Commit {
                seq: self.last_seq,
                replies_to: Some(id),
                ..Commit::default()
            }));
        }
    }

    /// Runs the adapter's `__rune.close()` and waits for the promise it returns.
    fn close(&mut self) {
        for (_, r) in self.calls.borrow_mut().drain() {
            r.cancel();
        }
        for (_, (channel, r)) in self.streams.borrow_mut().drain() {
            // Cancel first: a producer woken by the close is then dropped, not polled on.
            r.cancel();
            channel.close();
        }
        self.arm(self.options.shutdown_timeout);
        let pending = self.ctx.with(|ctx| {
            let call = || -> rquickjs::Result<bool> {
                let rune: Object = ctx.globals().get("__rune")?;
                let Some(close) = rune.get::<_, Option<Function>>("close")? else {
                    return Ok(false);
                };
                let v: Value = close.call(())?;
                if let Some(p) = v.into_promise() {
                    ctx.globals().set("__rune_closing", p)?;
                    return Ok(true);
                }
                Ok(false)
            };
            call().unwrap_or_else(|e| {
                (self.options.log)(Level::Error, &format!("closing: {}", caught(&ctx, e)));
                false
            })
        });
        self.disarm();
        if !pending {
            self.settle();
            return;
        }
        let until = Instant::now() + self.options.shutdown_timeout;
        loop {
            let next = self.settle();
            let state = self.ctx.with(|ctx| {
                ctx.globals()
                    .get::<_, Promise>("__rune_closing")
                    .map(|p| p.state())
                    .unwrap_or(PromiseState::Resolved)
            });
            if state != PromiseState::Pending {
                return;
            }
            let now = Instant::now();
            if now >= until {
                (self.options.log)(Level::Warn, "teardown timed out; finalizers still running");
                return;
            }
            // Only timers can move a pending promise along now.
            match next {
                Some(at) => std::thread::sleep(at.min(until).saturating_duration_since(now)),
                None => {
                    (self.options.log)(Level::Warn, "teardown is waiting on nothing; giving up");
                    return;
                }
            }
        }
    }
}

/// `__rune_host.streamOpen/streamPull/streamClose` (host streams, see [`stream`]).
fn stream_bridge<'js>(
    ctx: &Ctx<'js>,
    bridge: &Object<'js>,
    inbox: &mpsc::Sender<In>,
    streams: &Streams,
    fns: &HostFunctions,
) -> rquickjs::Result<()> {
    let (inbox, s, fns) = (inbox.clone(), streams.clone(), fns.clone());
    bridge.set(
        "streamOpen",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, name: String, id: u32, args: Value<'_>, buffer: Value<'_>| {
                let args: serde_json::Value = decode(&ctx, args, "host stream")?;
                let buffer: stream::Buffer = if buffer.is_null() || buffer.is_undefined() {
                    stream::Buffer::default()
                } else {
                    decode(&ctx, buffer, "stream buffer")?
                };
                let inbox = inbox.clone();
                let channel = stream::Channel::new(buffer, move || {
                    let _ = inbox.send(In::StreamWake(id));
                });
                let Some(fut) = fns.start_stream(&name, args, channel.clone()) else {
                    return Err(Exception::throw_reference(
                        &ctx,
                        &format!("effect-rune: no host stream {name:?}"),
                    ));
                };
                let running = host::spawn(&name, fut, |_| {})
                    .map_err(|e| Exception::throw_internal(&ctx, &e))?;
                s.borrow_mut().insert(id, (channel, running));
                Ok::<_, rquickjs::Error>(())
            },
        )?,
    )?;
    bridge.set(
        "streamPull",
        Function::new(ctx.clone(), pull_fn(streams.clone()))?,
    )?;
    let s = streams.clone();
    bridge.set(
        "streamClose",
        Function::new(ctx.clone(), move |id: u32| {
            let removed = s.borrow_mut().remove(&id);
            if let Some((channel, running)) = removed {
                // Cancel first: an async producer the close wakes is then dropped at that wake,
                // instead of being polled past its `sink.closed()` (a blocking one is inside a
                // poll already, and the close unblocks its send).
                running.cancel();
                channel.close();
            }
        })?,
    )
}

fn pull_fn(streams: Streams) -> impl for<'js> Fn(Ctx<'js>, u32) -> rquickjs::Result<Object<'js>> {
    move |ctx, id| pull_batch(ctx, &streams, id)
}

/// `{ items, end }`: what stream `id` buffered, and how it ended once nothing is left.
fn pull_batch<'js>(ctx: Ctx<'js>, streams: &Streams, id: u32) -> rquickjs::Result<Object<'js>> {
    let pulled = streams.borrow().get(&id).map(|(c, _)| c.pull());
    let (items, end) = pulled.unwrap_or_else(|| {
        let message = "the stream is closed".to_owned();
        (Vec::new(), Some(stream::End::Broken { message }))
    });
    let to_js =
        |e: rquickjs_serde::Error| Exception::throw_type(&ctx, &format!("effect-rune: {e}"));
    let array = rquickjs::Array::new(ctx.clone())?;
    for (i, v) in items.iter().enumerate() {
        array.set(i, rquickjs_serde::to_value(ctx.clone(), v).map_err(to_js)?)?;
    }
    let batch = Object::new(ctx.clone())?;
    batch.set("items", array)?;
    match end {
        Some(e) => batch.set(
            "end",
            rquickjs_serde::to_value(ctx.clone(), &e).map_err(to_js)?,
        )?,
        None => batch.set("end", rquickjs::Undefined)?,
    }
    Ok(batch)
}

/// A loaded part: its name, source and parsed source map.
type Loaded = (String, Vec<u8>, Option<sourcemap::SourceMap>);

fn load(script: &Script) -> Result<Vec<Loaded>, String> {
    script
        .parts
        .iter()
        .map(|p| {
            let source = p.source.load()?;
            // A map that does not parse only costs readable positions.
            let map = match p.map.as_ref().map(Source::load).transpose()? {
                Some(bytes) => sourcemap::SourceMap::parse(&bytes)
                    .map_err(|e| eprintln!("effect-rune: ignoring {}'s source map: {e}", p.name))
                    .ok(),
                None => None,
            };
            Ok((p.name.clone(), source, map))
        })
        .collect()
}

/// Evaluates `parts` in order in the global scope, registering their source maps first.
fn eval_parts(ctx: &Ctx<'_>, parts: Vec<Loaded>) -> Result<(), String> {
    for (name, source, map) in parts {
        if let Some(map) = map {
            MAPS.with(|m| m.borrow_mut().insert(name.clone(), map));
        }
        let mut opts = EvalOptions::default();
        opts.global = true;
        opts.strict = false;
        opts.filename = Some(name);
        ctx.eval_with_options::<(), _>(source, opts)
            .map_err(|e| caught(ctx, e))?;
    }
    Ok(())
}

thread_local! {
    /// The source maps of the parts this `effect-js` thread evaluated, by part name.
    static MAPS: RefCell<HashMap<String, sourcemap::SourceMap>> = RefCell::default();
}

/// `text` with positions in mapped parts turned into source positions.
fn remapped(text: &str) -> String {
    MAPS.with(|m| {
        let maps = m.borrow();
        if maps.is_empty() {
            return text.to_owned();
        }
        sourcemap::remap(text, |name| maps.get(name))
    })
}

fn decode<T: serde::de::DeserializeOwned>(
    ctx: &Ctx<'_>,
    v: Value<'_>,
    what: &str,
) -> rquickjs::Result<T> {
    rquickjs_serde::from_value(v)
        .map_err(|e| Exception::throw_type(ctx, &format!("effect-rune: bad {what}: {e}")))
}

/// The message and stack of what `err` threw.
fn caught<'js>(ctx: &Ctx<'js>, err: rquickjs::Error) -> String {
    match CaughtError::from_error(ctx, err) {
        CaughtError::Exception(e) => caught_exception(&e),
        CaughtError::Value(v) => show(ctx, v),
        CaughtError::Error(e) => e.to_string(),
    }
}

fn show<'js>(ctx: &Ctx<'js>, v: Value<'js>) -> String {
    if let Some(e) = v
        .as_object()
        .and_then(|o| Exception::from_object(o.clone()))
    {
        return caught_exception(&e);
    }
    ctx.json_stringify(v)
        .ok()
        .flatten()
        .and_then(|s| s.to_string().ok())
        .unwrap_or_else(|| "<unprintable>".into())
}

fn caught_exception(e: &Exception<'_>) -> String {
    let msg = e.message().unwrap_or_default();
    match e.stack() {
        Some(stack) if !stack.is_empty() => format!("{msg}\n{}", remapped(&stack)),
        _ => msg,
    }
}
