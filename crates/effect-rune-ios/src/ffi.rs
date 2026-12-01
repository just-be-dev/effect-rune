//! The C ABI the Swift shell calls (`include/effect_rune.h`). One app per process: the app crate
//! exports `effect_rune_app_new` with [`export!`](crate::export); everything else is here and
//! takes the opaque `EffectRuneApp *` it returned. Call every function on the main thread.
#![allow(unsafe_code)]

use std::ffi::{CString, c_char, c_void};
use std::sync::Arc;

use rune::TouchPhase;

use crate::{Embedded, IosApp};

/// What the C ABI needs of an [`Embedded`], with the state type erased.
trait Host {
    fn frame(&mut self) -> rune::embed::EmbedFrame;
    fn touch(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32, time: f64);
    fn resize(&mut self, viewport: (f32, f32), scale: f32);
    fn set_safe_area(&mut self, insets: [f32; 4]);
    fn set_dark(&mut self, dark: bool);
    fn detach_surface(&mut self);
    fn elements_json(&self) -> String;
    fn startup(&self) -> (Option<std::time::Duration>, Option<std::time::Duration>);
}

impl<S: 'static> Host for Embedded<S> {
    fn frame(&mut self) -> rune::embed::EmbedFrame {
        Embedded::frame(self)
    }
    fn touch(&mut self, id: u64, phase: TouchPhase, x: f32, y: f32, time: f64) {
        Embedded::touch(self, id, phase, x, y, time);
    }
    fn resize(&mut self, viewport: (f32, f32), scale: f32) {
        Embedded::resize(self, viewport, scale);
    }
    fn set_safe_area(&mut self, insets: [f32; 4]) {
        Embedded::set_safe_area(self, insets);
    }
    fn set_dark(&mut self, dark: bool) {
        Embedded::set_dark(self, dark);
    }
    fn detach_surface(&mut self) {
        Embedded::detach_surface(self);
    }
    fn elements_json(&self) -> String {
        Embedded::elements_json(self)
    }
    fn startup(&self) -> (Option<std::time::Duration>, Option<std::time::Duration>) {
        Embedded::startup(self)
    }
}

/// The opaque app handle Swift holds.
pub struct EffectRuneApp(Box<dyn Host>);

/// Mirrors `EffectRuneFrame` in the header.
#[repr(C)]
pub struct EffectRuneFrame {
    pub drew: bool,
    /// Another display-link tick is wanted (springs, pending input, live bindings).
    pub animating: bool,
    /// Seconds until a timer wants a frame; negative when none is pending.
    pub wake_after: f64,
}

/// Called from any thread when the app wants a frame.
pub type WakeFn = extern "C" fn(ctx: *mut c_void);
/// Called once when the last waker is dropped, to release `ctx`.
pub type ReleaseFn = extern "C" fn(ctx: *mut c_void);

struct WakeCtx {
    wake: WakeFn,
    release: ReleaseFn,
    ctx: *mut c_void,
}

// SAFETY: the header requires `wake` to be callable from any thread with `ctx`, and `release` to
// be callable from any thread once.
unsafe impl Send for WakeCtx {}
unsafe impl Sync for WakeCtx {}

impl Drop for WakeCtx {
    fn drop(&mut self) {
        (self.release)(self.ctx);
    }
}

/// Builds the app for [`export!`](crate::export). Not for calling directly.
///
/// # Safety
/// As `effect_rune_app_new` in the header: `layer` is a `CAMetalLayer *` that outlives the app,
/// called on the main thread.
#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub unsafe fn new_app<S: 'static>(
    layer: *mut c_void,
    width: f32,
    height: f32,
    scale: f32,
    dark: bool,
    wake: WakeFn,
    release: ReleaseFn,
    ctx: *mut c_void,
    app: fn() -> IosApp<S>,
) -> *mut EffectRuneApp {
    let waker_ctx = Arc::new(WakeCtx { wake, release, ctx });
    let waker: rune::Waker = Arc::new(move || (waker_ctx.wake)(waker_ctx.ctx));
    // SAFETY: forwarded from the caller.
    match unsafe { Embedded::attach(layer, app(), (width, height), scale, dark, waker) } {
        Ok(e) => Box::into_raw(Box::new(EffectRuneApp(Box::new(e)))),
        Err(e) => {
            eprintln!("effect-rune: could not attach to the layer: {e}");
            std::ptr::null_mut()
        }
    }
}

/// Exports `effect_rune_app_new` for `$app: fn() -> IosApp<S>`. Put it once in the app's
/// `staticlib` crate, which needs `unsafe_code` at `deny` (not `forbid`) to allow it.
#[macro_export]
macro_rules! export {
    ($app:path) => {
        /// Creates the app on `layer` (see `effect_rune.h`).
        ///
        /// # Safety
        /// As documented in `effect_rune.h`.
        #[allow(unsafe_code)]
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn effect_rune_app_new(
            layer: *mut ::std::ffi::c_void,
            width: f32,
            height: f32,
            scale: f32,
            dark: bool,
            wake: $crate::ffi::WakeFn,
            release: $crate::ffi::ReleaseFn,
            ctx: *mut ::std::ffi::c_void,
        ) -> *mut $crate::ffi::EffectRuneApp {
            // SAFETY: the caller upholds the header's contract.
            unsafe {
                $crate::ffi::new_app(layer, width, height, scale, dark, wake, release, ctx, $app)
            }
        }
    };
}

/// # Safety
/// `app` came from `effect_rune_app_new` and was not freed.
unsafe fn app<'a>(app: *mut EffectRuneApp) -> &'a mut dyn Host {
    // SAFETY: the caller upholds it; the main thread is the only one touching `app`.
    unsafe { &mut *(*app).0 }
}

/// Warms Rune's Metal device and pipeline on a background thread. Call early in launch.
#[unsafe(no_mangle)]
pub extern "C" fn effect_rune_prewarm() {
    rune::embed::prewarm();
}

/// # Safety
/// `app` is live; main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_rune_app_frame(a: *mut EffectRuneApp) -> EffectRuneFrame {
    // SAFETY: forwarded.
    let f = unsafe { app(a) }.frame();
    EffectRuneFrame {
        drew: f.drew,
        animating: f.animating,
        wake_after: f.wake_after_secs.unwrap_or(-1.0),
    }
}

/// `phase`: 0 began, 1 moved, 2 ended, 3 cancelled.
///
/// # Safety
/// `app` is live; main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_rune_app_touch(
    a: *mut EffectRuneApp,
    id: u64,
    phase: u32,
    x: f32,
    y: f32,
    time: f64,
) {
    let phase = match phase {
        0 => TouchPhase::Started,
        1 => TouchPhase::Moved,
        2 => TouchPhase::Ended,
        _ => TouchPhase::Cancelled,
    };
    // SAFETY: forwarded.
    unsafe { app(a) }.touch(id, phase, x, y, time);
}

/// # Safety
/// `app` is live; main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_rune_app_resize(
    a: *mut EffectRuneApp,
    width: f32,
    height: f32,
    scale: f32,
) {
    // SAFETY: forwarded.
    unsafe { app(a) }.resize((width, height), scale);
}

/// # Safety
/// `app` is live; main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_rune_app_safe_area(
    a: *mut EffectRuneApp,
    top: f32,
    right: f32,
    bottom: f32,
    left: f32,
) {
    // SAFETY: forwarded.
    unsafe { app(a) }.set_safe_area([top, right, bottom, left]);
}

/// # Safety
/// `app` is live; main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_rune_app_dark(a: *mut EffectRuneApp, dark: bool) {
    // SAFETY: forwarded.
    unsafe { app(a) }.set_dark(dark);
}

/// Drops the surface (entering the background); the next `frame` after `resize` reattaches.
///
/// # Safety
/// `app` is live; main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_rune_app_detach(a: *mut EffectRuneApp) {
    // SAFETY: forwarded.
    unsafe { app(a) }.detach_surface();
}

/// The keyed elements as JSON; free with `effect_rune_string_free`.
///
/// # Safety
/// `app` is live; main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_rune_app_elements(a: *mut EffectRuneApp) -> *mut c_char {
    // SAFETY: forwarded.
    let json = unsafe { app(a) }.elements_json();
    CString::new(json).unwrap_or_default().into_raw()
}

/// Milliseconds from `effect_rune_app_new` to the first commit applied (`commit`) and to the
/// first frame drawn with it (`frame`); negative until each happened.
///
/// # Safety
/// `app` is live; main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_rune_app_startup(
    a: *mut EffectRuneApp,
    commit: *mut f64,
    frame: *mut f64,
) {
    // SAFETY: forwarded.
    let (c, f) = unsafe { app(a) }.startup();
    let ms = |d: Option<std::time::Duration>| d.map_or(-1.0, |d| d.as_secs_f64() * 1000.0);
    // SAFETY: the header requires valid out pointers.
    unsafe {
        *commit = ms(c);
        *frame = ms(f);
    }
}

/// Shuts the script down (its finalizers run) and frees the app.
///
/// # Safety
/// `app` came from `effect_rune_app_new` and is not used again; main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_rune_app_free(a: *mut EffectRuneApp) {
    if !a.is_null() {
        // SAFETY: forwarded; `a` came from `Box::into_raw`.
        drop(unsafe { Box::from_raw(a) });
    }
}

/// # Safety
/// `s` came from `effect_rune_app_elements`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn effect_rune_string_free(s: *mut c_char) {
    if !s.is_null() {
        // SAFETY: `s` came from `CString::into_raw`.
        drop(unsafe { CString::from_raw(s) });
    }
}
