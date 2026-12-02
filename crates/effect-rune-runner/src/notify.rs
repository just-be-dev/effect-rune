//! System notifications for `RuneNotify` (docs/DESIGN.md section 6.2, "M7 as built"), over
//! `rune-notify`: post, remove, read or ask for permission, and take clicks.
//!
//! Where a notification can post differs by platform: on macOS only from a `.app` bundle with a
//! bundle id (`effect-rune package`), so `effect-rune run` reports `available: false`; on Windows
//! once the process has an identity; on Linux when a notification server answers on the session
//! bus. Clicks queue up from launch; `effect-rune/notify.nextClick` takes the next one.
//!
//! On Windows, [`install`] registers the app's identity (`app_id`, name, icon) under
//! `HKEY_CURRENT_USER`, which also sets the process's AppUserModelID; it runs before the window
//! opens, as `rune-notify` asks.

use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use effect_rune_js::HostFunctions;
use rune_notify::{Click, Identity, Notification, Permission};
use serde::{Deserialize, Serialize};

use crate::services::ServiceConfig;

/// What `RuneNotify.post` sends.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Post {
    id: String,
    title: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    sound: Option<bool>,
    /// Strings a click hands back (`Click.info`).
    #[serde(default)]
    info: Vec<(String, String)>,
    /// Buttons, as `[id, label]`.
    #[serde(default)]
    actions: Vec<(String, String)>,
}

impl Post {
    fn notification(self) -> Notification {
        let mut n = Notification::new(self.id, self.title)
            .body(self.body.unwrap_or_default())
            .sound(self.sound.unwrap_or(false));
        for (k, v) in self.info {
            n = n.info(k, v);
        }
        for (id, label) in self.actions {
            n = n.action(id, label);
        }
        n
    }
}

#[derive(Deserialize)]
struct Ids {
    ids: Vec<String>,
}

/// A click, as the script sees it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClickJson {
    pub id: String,
    /// The button clicked, or null for the notification itself.
    pub action: Option<String>,
    pub info: Vec<(String, String)>,
}

impl From<Click> for ClickJson {
    fn from(c: Click) -> Self {
        ClickJson {
            action: c.action().map(str::to_owned),
            id: c.id,
            info: c.info,
        }
    }
}

/// `Permission` by its TS name.
pub fn permission_name(p: Permission) -> &'static str {
    match p {
        Permission::Allowed => "allowed",
        Permission::Provisional => "provisional",
        Permission::NotDetermined => "notDetermined",
        Permission::Denied => "denied",
        _ => "unavailable",
    }
}

/// Clicks not yet taken, and the calls waiting for one.
#[derive(Default)]
struct Queue {
    clicks: VecDeque<ClickJson>,
    waiting: Vec<Waker>,
}

/// The clicks `on_click` hands over, shared by every `nextClick` call.
#[derive(Clone, Default)]
pub struct Clicks(Arc<Mutex<Queue>>);

impl Clicks {
    fn lock(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queues a click and wakes the calls waiting for one.
    pub fn push(&self, c: ClickJson) {
        let waiting = {
            let mut q = self.lock();
            q.clicks.push_back(c);
            std::mem::take(&mut q.waiting)
        };
        waiting.into_iter().for_each(Waker::wake);
    }

    /// The next click, waiting for one. Dropping the future (the call interrupted) leaves the
    /// queue as it was.
    pub fn next(&self) -> Next {
        Next(self.clone())
    }
}

/// [`Clicks::next`]'s future.
pub struct Next(Clicks);

impl Future for Next {
    type Output = ClickJson;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<ClickJson> {
        let mut q = self.0.lock();
        match q.clicks.pop_front() {
            Some(c) => Poll::Ready(c),
            None => {
                q.waiting.push(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

/// Adds `effect-rune/notify.available`, `.permission`, `.requestPermission`, `.post`, `.remove`
/// and `.nextClick`, and starts taking clicks (so a click that launched the app is kept).
pub fn install(host: HostFunctions, config: &ServiceConfig) -> HostFunctions {
    let clicks = Clicks::default();
    let sink = clicks.clone();
    rune_notify::on_click(move |c| sink.push(c.into()));
    let mut identity = Identity::new(&config.app_id, &config.name);
    if let Some(icon) = &config.icon {
        identity = identity.icon(icon);
    }
    // Windows: the process's AppUserModelID (also its taskbar group) and the name and icon its
    // toasts show. Rune asks for it before a window opens; macOS and Linux write nothing.
    if let Err(e) = rune_notify::register(&identity) {
        eprintln!("effect-rune-runner: notification identity: {e}");
    }
    host.add_blocking("effect-rune/notify.available", |(): ()| {
        Ok::<_, String>(rune_notify::available())
    })
    .add_blocking("effect-rune/notify.permission", |(): ()| {
        permission(rune_notify::permission)
    })
    .add_blocking("effect-rune/notify.requestPermission", |(): ()| {
        permission(rune_notify::request_permission)
    })
    .add_blocking("effect-rune/notify.post", |p: Post| {
        Ok::<_, String>(rune_notify::post(&p.notification()))
    })
    .add_blocking("effect-rune/notify.remove", |i: Ids| {
        let ids: Vec<&str> = i.ids.iter().map(String::as_str).collect();
        rune_notify::remove(&ids);
        Ok::<_, String>(())
    })
    .add("effect-rune/notify.nextClick", move |(): ()| {
        let next = clicks.next();
        async move { Ok::<_, String>(next.await) }
    })
}

/// Runs `ask`, whose callback may come on any thread, and waits for the permission's name.
fn permission(
    ask: impl FnOnce(Box<dyn FnOnce(Permission) + Send>),
) -> Result<&'static str, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    ask(Box::new(move |p| {
        let _ = tx.send(p);
    }));
    rx.recv()
        .map(permission_name)
        .map_err(|_| "no answer about notification permission".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_queue_and_wake() {
        let clicks = Clicks::default();
        let waiter = {
            let c = clicks.clone();
            std::thread::spawn(move || {
                // A minimal executor: park until woken.
                let thread = std::thread::current();
                struct Unpark(std::thread::Thread);
                impl std::task::Wake for Unpark {
                    fn wake(self: Arc<Self>) {
                        self.0.unpark();
                    }
                }
                let waker = Waker::from(Arc::new(Unpark(thread)));
                let mut cx = Context::from_waker(&waker);
                let mut f = std::pin::pin!(c.next());
                loop {
                    if let Poll::Ready(c) = f.as_mut().poll(&mut cx) {
                        return c;
                    }
                    std::thread::park();
                }
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(20));
        let click = Click {
            id: "n1".into(),
            info: vec![
                ("rune.action".into(), "open".into()),
                ("k".into(), "v".into()),
            ],
        };
        clicks.push(click.into());
        let got = waiter.join().unwrap();
        assert_eq!(got.id, "n1");
        assert_eq!(got.action.as_deref(), Some("open"));
        assert!(got.info.contains(&("k".into(), "v".into())));
    }

    #[test]
    fn post_decodes_from_the_script() {
        let p: Post = serde_json::from_value(serde_json::json!({
            "id": "a", "title": "Hi", "body": "there", "info": [["k", "v"]], "actions": [["ok", "OK"]]
        }))
        .unwrap();
        let n = p.notification();
        let want = Notification::new("a", "Hi")
            .body("there")
            .info("k", "v")
            .action("ok", "OK");
        assert_eq!(n, want);
        assert_eq!(permission_name(Permission::NotDetermined), "notDetermined");
    }
}
