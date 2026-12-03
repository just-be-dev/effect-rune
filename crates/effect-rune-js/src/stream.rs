//! Host-pushed streams (docs/DESIGN.md, "Host streams"): a host function that sends the script
//! many values, which the script reads as an Effect `Stream`.
//!
//! The producer runs on a thread of its own, as a host call does, and sends into a bounded
//! [`Channel`]. The script pulls: each pull takes everything buffered at once (one batch, one
//! JS turn), and a pull that finds nothing leaves a flag, so the producer's next value sends one
//! wake through the `effect-js` inbox, however many values follow it. A full buffer holds the
//! producer back ([`Strategy::Suspend`], the default), drops the new value
//! ([`Strategy::Dropping`]) or the oldest ([`Strategy::Sliding`]). When the script stops
//! listening (the Stream's scope closes) the channel closes: sends fail with [`Closed`], a
//! producer waiting for room or for [`StreamSink::closed`] wakes, [`StreamSink::on_close`]
//! callbacks run, and an async producer's future is dropped at its next wake.

use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What a full buffer does with the next value.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Strategy {
    /// The producer waits until the script has taken values (`send` awaits, `send_blocking`
    /// blocks). Nothing is lost.
    #[default]
    Suspend,
    /// The new value is dropped.
    Dropping,
    /// The oldest buffered value is dropped to make room.
    Sliding,
}

/// How many values may wait for the script, and what happens past that. The script picks it
/// when it opens the stream (`RuneHostFn.stream(.., { buffer })`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Buffer {
    /// At least 1.
    pub capacity: usize,
    pub strategy: Strategy,
}

impl Default for Buffer {
    fn default() -> Self {
        Buffer {
            capacity: 256,
            strategy: Strategy::Suspend,
        }
    }
}

/// The script stopped listening: the Stream's scope closed or the runtime shut down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Closed;

impl fmt::Display for Closed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the script stopped listening")
    }
}

impl std::error::Error for Closed {}

/// How a stream ended, as the script's pull sees it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "_tag")]
pub(crate) enum End {
    /// The producer returned `Ok(())`.
    Done,
    /// The producer returned `Err(error)`; the script decodes `error` with its error schema.
    Failed { error: Value },
    /// The stream broke: bad arguments, an item that did not encode.
    Broken { message: String },
}

/// The buffer between one producer and the script.
pub(crate) struct Channel {
    state: Mutex<State>,
    /// Blocking senders wait here for room.
    room: Condvar,
    /// Tells the `effect-js` thread a waiting pull has something now.
    wake: Box<dyn Fn() + Send + Sync>,
}

struct State {
    queue: VecDeque<Value>,
    buffer: Buffer,
    end: Option<End>,
    closed: bool,
    /// A pull found nothing: the next value (or the end) wakes the script.
    waiting: bool,
    /// Async senders waiting for room.
    senders: Vec<Waker>,
    /// `closed()` futures.
    watchers: Vec<Waker>,
    on_close: Vec<Box<dyn FnOnce() + Send>>,
}

enum Offer {
    Sent,
    Full(Value),
    Closed,
}

impl Channel {
    pub(crate) fn new(buffer: Buffer, wake: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Channel {
            state: Mutex::new(State {
                queue: VecDeque::new(),
                buffer: Buffer {
                    capacity: buffer.capacity.max(1),
                    ..buffer
                },
                end: None,
                closed: false,
                waiting: false,
                senders: Vec::new(),
                watchers: Vec::new(),
                on_close: Vec::new(),
            }),
            room: Condvar::new(),
            wake: Box::new(wake),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A producer that panicked while holding the lock left consistent data: every update
        // under it is a single push or pop.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Buffers `v`, or says why not. A full `Suspend` buffer registers `waker`.
    fn offer(&self, v: Value, waker: Option<&Waker>) -> Offer {
        let mut s = self.lock();
        if s.closed || s.end.is_some() {
            return Offer::Closed;
        }
        if s.queue.len() >= s.buffer.capacity {
            match s.buffer.strategy {
                Strategy::Suspend => {
                    if let Some(w) = waker
                        && !s.senders.iter().any(|x| x.will_wake(w))
                    {
                        s.senders.push(w.clone());
                    }
                    return Offer::Full(v);
                }
                Strategy::Dropping => return Offer::Sent,
                Strategy::Sliding => {
                    s.queue.pop_front();
                }
            }
        }
        s.queue.push_back(v);
        let wake = std::mem::take(&mut s.waiting);
        drop(s);
        if wake {
            (self.wake)();
        }
        Offer::Sent
    }

    fn send_blocking(&self, mut v: Value) -> Result<(), Closed> {
        loop {
            match self.offer(v, None) {
                Offer::Sent => return Ok(()),
                Offer::Closed => return Err(Closed),
                Offer::Full(back) => {
                    v = back;
                    let s = self.lock();
                    if s.closed || s.queue.len() < s.buffer.capacity {
                        continue;
                    }
                    drop(self.room.wait(s).unwrap_or_else(|e| e.into_inner()));
                }
            }
        }
    }

    /// Ends the stream after what is buffered. The first end wins; none after a close.
    pub(crate) fn finish(&self, end: End) {
        let mut s = self.lock();
        if s.closed || s.end.is_some() {
            return;
        }
        s.end = Some(end);
        let wake = std::mem::take(&mut s.waiting);
        drop(s);
        if wake {
            (self.wake)();
        }
    }

    /// Takes everything buffered, and the end once nothing is left before it. Nothing at all
    /// arms the wake.
    pub(crate) fn pull(&self) -> (Vec<Value>, Option<End>) {
        let mut s = self.lock();
        let items: Vec<Value> = s.queue.drain(..).collect();
        let end = s.end.clone();
        if items.is_empty() && end.is_none() && !s.closed {
            s.waiting = true;
        }
        let senders = std::mem::take(&mut s.senders);
        drop(s);
        if !items.is_empty() {
            self.room.notify_all();
            senders.into_iter().for_each(Waker::wake);
        }
        (items, end)
    }

    /// The script stopped listening: drops what is buffered and wakes every waiting producer.
    pub(crate) fn close(&self) {
        let mut s = self.lock();
        if s.closed {
            return;
        }
        s.closed = true;
        s.waiting = false;
        s.queue.clear();
        let senders = std::mem::take(&mut s.senders);
        let watchers = std::mem::take(&mut s.watchers);
        let on_close = std::mem::take(&mut s.on_close);
        drop(s);
        self.room.notify_all();
        senders.into_iter().for_each(Waker::wake);
        watchers.into_iter().for_each(Waker::wake);
        on_close.into_iter().for_each(|f| f());
    }

    fn is_closed(&self) -> bool {
        self.lock().closed
    }
}

/// Where a stream's producer sends its values: what `HostFunctions::add_stream` hands the
/// function. Cheap to clone; every clone sends into the same stream.
///
/// The function's return ends the stream: `Ok(())` completes the script's Stream, `Err(e)` fails
/// it with `e` (decoded by the declaration's `error` schema). Sends fail with [`Closed`] once the
/// script stops listening; a producer should return then.
pub struct StreamSink<T> {
    channel: Arc<Channel>,
    _item: PhantomData<fn(T)>,
}

impl<T> Clone for StreamSink<T> {
    fn clone(&self) -> Self {
        StreamSink {
            channel: self.channel.clone(),
            _item: PhantomData,
        }
    }
}

impl<T> fmt::Debug for StreamSink<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StreamSink")
            .field("closed", &self.is_closed())
            .finish()
    }
}

impl<T: Serialize> StreamSink<T> {
    pub(crate) fn new(channel: Arc<Channel>) -> Self {
        StreamSink {
            channel,
            _item: PhantomData,
        }
    }

    fn encode(&self, item: T) -> Result<Value, Closed> {
        serde_json::to_value(item).map_err(|e| {
            self.channel.finish(End::Broken {
                message: format!("an item did not encode: {e}"),
            });
            Closed
        })
    }

    /// Sends `item`, waiting for room while the buffer is full (`Suspend`). An item that does
    /// not encode to JSON breaks the stream and fails with `Closed`.
    pub fn send(&self, item: T) -> impl Future<Output = Result<(), Closed>> + Send + 'static {
        let encoded = self.encode(item);
        SendItem {
            channel: self.channel.clone(),
            item: encoded.ok(),
        }
    }

    /// Sends `item`, blocking this thread while the buffer is full (`Suspend`). For blocking
    /// producers (`add_stream_blocking`).
    pub fn send_blocking(&self, item: T) -> Result<(), Closed> {
        let v = self.encode(item)?;
        self.channel.send_blocking(v)
    }
}

impl<T> StreamSink<T> {
    /// Whether the script stopped listening.
    pub fn is_closed(&self) -> bool {
        self.channel.is_closed()
    }

    /// Resolves once the script stops listening: race it against a read to stop at once.
    pub fn closed(&self) -> impl Future<Output = ()> + Send + 'static {
        Watch {
            channel: self.channel.clone(),
        }
    }

    /// Runs `f` on the thread that closes the stream, once, when the script stops listening (at
    /// once if it has). For unblocking a blocking read: shut the socket down, kill the child.
    pub fn on_close(&self, f: impl FnOnce() + Send + 'static) {
        let mut s = self.channel.lock();
        if s.closed {
            drop(s);
            f();
        } else {
            s.on_close.push(Box::new(f));
        }
    }
}

struct SendItem {
    channel: Arc<Channel>,
    item: Option<Value>,
}

impl Future for SendItem {
    type Output = Result<(), Closed>;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let Some(v) = self.item.take() else {
            // Encoding failed, or polled after it finished.
            return Poll::Ready(Err(Closed));
        };
        match self.channel.offer(v, Some(cx.waker())) {
            Offer::Sent => Poll::Ready(Ok(())),
            Offer::Closed => Poll::Ready(Err(Closed)),
            Offer::Full(v) => {
                self.item = Some(v);
                Poll::Pending
            }
        }
    }
}

struct Watch {
    channel: Arc<Channel>,
}

impl Future for Watch {
    type Output = ();
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let mut s = self.channel.lock();
        if s.closed {
            return Poll::Ready(());
        }
        if !s.watchers.iter().any(|w| w.will_wake(cx.waker())) {
            s.watchers.push(cx.waker().clone());
        }
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    fn channel(capacity: usize, strategy: Strategy) -> (Arc<Channel>, Arc<AtomicUsize>) {
        let wakes = Arc::new(AtomicUsize::new(0));
        let w = wakes.clone();
        let c = Channel::new(Buffer { capacity, strategy }, move || {
            w.fetch_add(1, Ordering::SeqCst);
        });
        (c, wakes)
    }

    fn values(v: Vec<Value>) -> Vec<i64> {
        v.into_iter().map(|v| v.as_i64().unwrap()).collect()
    }

    #[test]
    fn values_arrive_in_order_in_batches_with_one_wake_per_wait() {
        let (c, wakes) = channel(1000, Strategy::Suspend);
        let sink = StreamSink::<i64>::new(c.clone());
        assert_eq!(c.pull(), (vec![], None));
        for i in 0..500 {
            sink.send_blocking(i).unwrap();
        }
        // 500 values, one wake: only the first found the script waiting.
        assert_eq!(wakes.load(Ordering::SeqCst), 1);
        let (items, end) = c.pull();
        assert_eq!(values(items), (0..500).collect::<Vec<_>>());
        assert_eq!(end, None);
        c.finish(End::Done);
        sink.send_blocking(1).unwrap_err();
        assert_eq!(c.pull(), (vec![], Some(End::Done)));
    }

    #[test]
    fn the_end_comes_after_buffered_values() {
        let (c, _) = channel(8, Strategy::Suspend);
        let sink = StreamSink::<i64>::new(c.clone());
        sink.send_blocking(1).unwrap();
        c.finish(End::Failed { error: json!("x") });
        let (items, end) = c.pull();
        assert_eq!(values(items), [1]);
        assert_eq!(end, Some(End::Failed { error: json!("x") }));
    }

    #[test]
    fn a_full_suspend_buffer_blocks_the_producer_until_a_pull() {
        let (c, _) = channel(2, Strategy::Suspend);
        let sink = StreamSink::<i64>::new(c.clone());
        let t = std::thread::spawn(move || {
            for i in 0..5 {
                sink.send_blocking(i).unwrap();
            }
        });
        let mut got = Vec::new();
        while got.len() < 5 {
            let (items, _) = c.pull();
            assert!(items.len() <= 2, "the buffer held more than its capacity");
            got.extend(values(items));
            std::thread::sleep(Duration::from_millis(5));
        }
        t.join().unwrap();
        assert_eq!(got, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn dropping_keeps_the_first_and_sliding_the_last() {
        for (strategy, kept) in [
            (Strategy::Dropping, [0, 1, 2]),
            (Strategy::Sliding, [7, 8, 9]),
        ] {
            let (c, _) = channel(3, strategy);
            let sink = StreamSink::<i64>::new(c.clone());
            for i in 0..10 {
                sink.send_blocking(i).unwrap();
            }
            assert_eq!(values(c.pull().0), kept, "{strategy:?}");
        }
    }

    #[test]
    fn closing_wakes_a_blocked_producer_and_runs_on_close() {
        let (c, _) = channel(1, Strategy::Suspend);
        let sink = StreamSink::<i64>::new(c.clone());
        let ran = Arc::new(AtomicUsize::new(0));
        let r = ran.clone();
        sink.on_close(move || {
            r.fetch_add(1, Ordering::SeqCst);
        });
        let s = sink.clone();
        let t = std::thread::spawn(move || {
            s.send_blocking(0).unwrap();
            s.send_blocking(1)
        });
        std::thread::sleep(Duration::from_millis(20));
        c.close();
        assert_eq!(t.join().unwrap(), Err(Closed));
        assert!(sink.is_closed());
        assert_eq!(ran.load(Ordering::SeqCst), 1);
        // Registered after the close: runs at once.
        let r = ran.clone();
        sink.on_close(move || {
            r.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(ran.load(Ordering::SeqCst), 2);
        assert_eq!(c.pull(), (vec![], None));
    }

    #[test]
    fn an_item_that_does_not_encode_breaks_the_stream() {
        struct Bad;
        impl Serialize for Bad {
            fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("no"))
            }
        }
        let (c, _) = channel(4, Strategy::Suspend);
        let sink = StreamSink::<Bad>::new(c.clone());
        assert_eq!(sink.send_blocking(Bad), Err(Closed));
        assert!(matches!(c.pull().1, Some(End::Broken { message }) if message.contains("no")));
    }
}
