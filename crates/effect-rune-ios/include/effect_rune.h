// effect-rune's C ABI for iOS shells (crates/effect-rune-ios/src/ffi.rs).
//
// One app per process. Call everything on the main thread, except the `wake` callback, which
// Rust calls from any thread. A C header for Swift (and C); C++ callers wrap it in extern "C". `swift/EffectRuneView.swift` is the UIKit view that drives it.
#ifndef EFFECT_RUNE_H
#define EFFECT_RUNE_H

#include <stdbool.h>
#include <stdint.h>

typedef struct EffectRuneApp EffectRuneApp;

typedef struct {
  bool drew;
  /// Another display-link tick is wanted (springs, pending input, live bindings).
  bool animating;
  /// Seconds until a timer wants a frame; negative when none is pending.
  double wake_after;
} EffectRuneFrame;

/// Called from any thread when the app wants a frame (the script committed, a timer fired).
typedef void (*EffectRuneWakeFn)(void *ctx);
/// Called once, from any thread, when `ctx` is no longer used.
typedef void (*EffectRuneReleaseFn)(void *ctx);

/// Warms the Metal device and pipelines on a background thread. Call early in launch.
void effect_rune_prewarm(void);

/// Attaches the app (exported by the app's Rust crate) to `layer`, a `CAMetalLayer *` that must
/// outlive it, and starts its script. Size in points, `scale` in pixels per point. Returns NULL
/// when the layer cannot be used.
EffectRuneApp *effect_rune_app_new(void *layer, float width, float height, float scale, bool dark,
                                   EffectRuneWakeFn wake, EffectRuneReleaseFn release, void *ctx);

/// Applies the script's commits, steps and presents one frame.
EffectRuneFrame effect_rune_app_frame(EffectRuneApp *app);

/// One touch in view points. `phase`: 0 began, 1 moved, 2 ended, 3 cancelled. `timestamp` in
/// seconds (`UITouch.timestamp`).
void effect_rune_app_touch(EffectRuneApp *app, uint64_t id, uint32_t phase, float x, float y,
                           double timestamp);

void effect_rune_app_resize(EffectRuneApp *app, float width, float height, float scale);
void effect_rune_app_safe_area(EffectRuneApp *app, float top, float right, float bottom,
                               float left);
void effect_rune_app_dark(EffectRuneApp *app, bool dark);

/// Drops the drawable surface (the app went to the background); `resize` and `frame` reattach.
void effect_rune_app_detach(EffectRuneApp *app);

/// The keyed elements on screen as a JSON array of `{key, role, label, text, rect}` (rect in
/// view points). Free with `effect_rune_string_free`.
char *effect_rune_app_elements(EffectRuneApp *app);
void effect_rune_string_free(char *s);

/// Milliseconds from `effect_rune_app_new` to the first commit applied and to the first frame
/// drawn with it; negative until each happened.
void effect_rune_app_startup(EffectRuneApp *app, double *commit, double *frame);

/// Shuts the script down (its finalizers run) and frees the app.
void effect_rune_app_free(EffectRuneApp *app);

#endif
