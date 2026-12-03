//! Host functions: async Rust the script calls by name (docs/DESIGN.md section 5.3).
//!
//! The script calls `RuneHostFn.call(name, args)` (an `Effect`); the `effect-js` thread decodes
//! the arguments and runs the function's future on a thread of its own, so the JS thread goes
//! on with timers and input. The result comes back through the thread's inbox and settles the
//! call. Interrupting the Effect cancels the call: the future is dropped at its next wake.
//!
//! The futures run on a plain executor (park until woken), not on tokio: a function that needs a
//! tokio runtime enters its own (`Handle::block_on`). A blocking function is fine as it is.
//!
//! A stream function (`add_stream`) runs the same way for as long as it sends: see
//! [`crate::stream`].

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::Thread;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::stream::{Channel, End, StreamSink};

/// What a host function settles with: a JSON value, or an error message.
pub type HostResult = Result<serde_json::Value, String>;

type BoxFuture = Pin<Box<dyn Future<Output = HostResult> + Send>>;
type Handler = Arc<dyn Fn(serde_json::Value) -> BoxFuture + Send + Sync>;
type StreamHandler = Arc<dyn Fn(serde_json::Value, Arc<Channel>) -> BoxFuture + Send + Sync>;

/// The functions a script may call, by name. Cheap to clone.
#[derive(Clone, Default)]
pub struct HostFunctions {
    fns: HashMap<String, Handler>,
    streams: HashMap<String, StreamHandler>,
}

impl HostFunctions {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an async function. `args` decode from what the script passed; a failure to decode
    /// fails the call with serde's message. `Err(e)` fails the script's Effect with
    /// `HostError { name, message: e.to_string() }`.
    pub fn add<A, R, E, Fut>(
        mut self,
        name: impl Into<String>,
        f: impl Fn(A) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        A: DeserializeOwned,
        R: Serialize,
        E: fmt::Display,
        Fut: Future<Output = Result<R, E>> + Send + 'static,
    {
        let name = name.into();
        let f = Arc::new(f);
        let label = name.clone();
        let handler: Handler = Arc::new(move |args| {
            let decoded: Result<A, String> =
                serde_json::from_value(args).map_err(|e| format!("bad arguments to {label}: {e}"));
            let fut = decoded.map(|a| f(a));
            Box::pin(async move {
                let r = fut?.await.map_err(|e| e.to_string())?;
                serde_json::to_value(r).map_err(|e| e.to_string())
            })
        });
        self.fns.insert(name, handler);
        self
    }

    /// Adds a blocking function: it runs on the call's own thread, as an async one does.
    pub fn add_blocking<A, R, E>(
        self,
        name: impl Into<String>,
        f: impl Fn(A) -> Result<R, E> + Send + Sync + 'static,
    ) -> Self
    where
        A: DeserializeOwned + Send + 'static,
        R: Serialize + Send + 'static,
        E: fmt::Display + Send + 'static,
    {
        let f = Arc::new(f);
        self.add(name, move |a: A| {
            let f = f.clone();
            async move { f(a) }
        })
    }

    /// Adds an async stream function: the script reads what it sends through `sink` as an
    /// Effect `Stream` (`RuneHostFn.stream(name, { args, item, error })`). It runs on a thread of
    /// its own until it returns: `Ok(())` completes the script's Stream, `Err(e)` fails it with
    /// `e` as JSON (the declaration's `error` schema decodes it). When the script stops
    /// listening, sends fail with [`Closed`](crate::Closed) and the future is dropped at its
    /// next wake (a pending `sink.send` or `sink.closed()` wakes then).
    pub fn add_stream<A, T, E, Fut>(
        mut self,
        name: impl Into<String>,
        f: impl Fn(A, StreamSink<T>) -> Fut + Send + Sync + 'static,
    ) -> Self
    where
        A: DeserializeOwned,
        T: Serialize,
        E: Serialize,
        Fut: Future<Output = Result<(), E>> + Send + 'static,
    {
        let name = name.into();
        let f = Arc::new(f);
        let label = name.clone();
        let handler: StreamHandler = Arc::new(move |args, channel: Arc<Channel>| {
            let decoded: Result<A, String> =
                serde_json::from_value(args).map_err(|e| format!("bad arguments to {label}: {e}"));
            let fut = decoded.map(|a| f(a, StreamSink::new(channel.clone())));
            // A producer that panics (or a future dropped before it finished) still ends the
            // script's Stream, instead of leaving it waiting forever. After a close it is a no-op.
            struct Unfinished(Arc<Channel>);
            impl Drop for Unfinished {
                fn drop(&mut self) {
                    self.0.finish(End::Broken {
                        message: "the stream's producer panicked".to_owned(),
                    });
                }
            }
            let guard = Unfinished(channel.clone());
            Box::pin(async move {
                let _guard = guard;
                let end = match fut {
                    Err(message) => End::Broken { message },
                    Ok(fut) => match fut.await {
                        Ok(()) => End::Done,
                        Err(e) => match serde_json::to_value(e) {
                            Ok(error) => End::Failed { error },
                            Err(e) => End::Broken {
                                message: format!("the error did not encode: {e}"),
                            },
                        },
                    },
                };
                channel.finish(end);
                Ok(serde_json::Value::Null)
            })
        });
        self.streams.insert(name, handler);
        self
    }

    /// Adds a blocking stream function: it sends with `sink.send_blocking`, which blocks while
    /// the script is behind, and should return once a send fails with `Closed` (or check
    /// `sink.is_closed()`, or unblock its read in `sink.on_close`).
    pub fn add_stream_blocking<A, T, E>(
        self,
        name: impl Into<String>,
        f: impl Fn(A, StreamSink<T>) -> Result<(), E> + Send + Sync + 'static,
    ) -> Self
    where
        A: DeserializeOwned + Send + 'static,
        T: Serialize + Send + 'static,
        E: Serialize + Send + 'static,
    {
        let f = Arc::new(f);
        self.add_stream(name, move |a: A, sink: StreamSink<T>| {
            let f = f.clone();
            async move { f(a, sink) }
        })
    }

    /// The registered names (calls and streams), sorted.
    pub fn names(&self) -> Vec<&str> {
        let mut v: Vec<&str> = self
            .fns
            .keys()
            .chain(self.streams.keys())
            .map(String::as_str)
            .collect();
        v.sort_unstable();
        v
    }

    pub(crate) fn start(&self, name: &str, args: serde_json::Value) -> Option<BoxFuture> {
        self.fns.get(name).map(|f| f(args))
    }

    pub(crate) fn start_stream(
        &self,
        name: &str,
        args: serde_json::Value,
        channel: Arc<Channel>,
    ) -> Option<BoxFuture> {
        self.streams.get(name).map(|f| f(args, channel))
    }
}

impl fmt::Debug for HostFunctions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("HostFunctions").field(&self.names()).finish()
    }
}

/// A call in flight: cancelling it drops the future at its next wake.
pub(crate) struct Running {
    cancelled: AtomicBool,
    thread: std::sync::OnceLock<Thread>,
}

impl Running {
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        if let Some(t) = self.thread.get() {
            t.unpark();
        }
    }
}

/// Runs `fut` on a new thread named after the call; `done` gets its result, unless the call
/// was cancelled first.
pub(crate) fn spawn(
    name: &str,
    fut: BoxFuture,
    done: impl FnOnce(HostResult) + Send + 'static,
) -> Result<Arc<Running>, String> {
    let running = Arc::new(Running {
        cancelled: AtomicBool::new(false),
        thread: std::sync::OnceLock::new(),
    });
    let r = running.clone();
    THREADS.fetch_add(1, Ordering::SeqCst);
    let handle = std::thread::Builder::new()
        .name(format!("effect-host {name}"))
        .spawn(move || {
            struct Count;
            impl Drop for Count {
                fn drop(&mut self) {
                    THREADS.fetch_sub(1, Ordering::SeqCst);
                }
            }
            let _count = Count;
            if let Some(result) = block_on(fut, &r.cancelled) {
                done(result);
            }
        })
        .map_err(|e| {
            THREADS.fetch_sub(1, Ordering::SeqCst);
            format!("starting a thread for {name}: {e}")
        })?;
    let _ = running.thread.set(handle.thread().clone());
    Ok(running)
}

/// Host call and stream threads alive in this process.
static THREADS: AtomicUsize = AtomicUsize::new(0);

/// How many host function threads (calls and streams) are running in this process: a leak
/// check for tests.
pub fn running_host_threads() -> usize {
    THREADS.load(Ordering::SeqCst)
}

struct Unpark(Thread);

impl Wake for Unpark {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

/// Polls `fut` on this thread, parking between wakes. `None` once `cancelled` is set.
fn block_on<F: Future>(fut: F, cancelled: &AtomicBool) -> Option<F::Output> {
    let mut fut = pin!(fut);
    let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    loop {
        if cancelled.load(Ordering::Acquire) {
            return None;
        }
        if let Poll::Ready(v) = fut.as_mut().poll(&mut cx) {
            return Some(v);
        }
        std::thread::park();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn calls_decode_args_and_encode_results() {
        let fns = HostFunctions::new()
            .add(
                "add",
                |(a, b): (i32, i32)| async move { Ok::<_, String>(a + b) },
            )
            .add_blocking("fail", |_: ()| Err::<(), _>("nope"));
        assert_eq!(fns.names(), ["add", "fail"]);
        let (tx, rx) = mpsc::channel();
        let t = tx.clone();
        spawn(
            "add",
            fns.start("add", serde_json::json!([2, 3])).unwrap(),
            move |r| t.send(r).unwrap(),
        )
        .unwrap();
        assert_eq!(rx.recv().unwrap(), Ok(serde_json::json!(5)));
        let t = tx.clone();
        spawn(
            "add",
            fns.start("add", serde_json::json!("x")).unwrap(),
            move |r| t.send(r).unwrap(),
        )
        .unwrap();
        assert!(
            rx.recv()
                .unwrap()
                .unwrap_err()
                .contains("bad arguments to add")
        );
        spawn(
            "fail",
            fns.start("fail", serde_json::Value::Null).unwrap(),
            move |r| tx.send(r).unwrap(),
        )
        .unwrap();
        assert_eq!(rx.recv().unwrap(), Err("nope".into()));
        assert!(fns.start("missing", serde_json::Value::Null).is_none());
    }

    #[test]
    fn cancelling_drops_a_pending_future() {
        struct Never;
        impl Future for Never {
            type Output = HostResult;
            fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<HostResult> {
                Poll::Pending
            }
        }
        let (tx, rx) = mpsc::channel::<HostResult>();
        let running = spawn("never", Box::pin(Never), move |r| tx.send(r).unwrap()).unwrap();
        running.cancel();
        // `done` was dropped unsent: the channel closes.
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }
}
