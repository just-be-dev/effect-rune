#!/usr/bin/env bash
# Xcode "Build Rust" phase: builds examples/counter-ios as a static library for the platform Xcode
# is building (simulator or device) and copies it to $DERIVED_FILE_DIR/libcounter_ios.a, which the
# app links. Also runnable by hand: PLATFORM_NAME=iphonesimulator CONFIGURATION=Debug ./build-rust.sh
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../../.." && pwd)"

# Xcode runs build phases with a minimal PATH: find cargo (rustup) and node/bun (mise).
export PATH="$HOME/.cargo/bin:$HOME/.local/share/mise/shims:/opt/homebrew/bin:/usr/local/bin:$PATH"

platform="${PLATFORM_NAME:-iphonesimulator}"
case "$platform" in
  iphonesimulator) target=aarch64-apple-ios-sim ;;
  iphoneos) target=aarch64-apple-ios ;;
  *) echo "error: unsupported platform ${PLATFORM_NAME}" >&2; exit 1 ;;
esac

profile=debug
flags=(--locked)
if [ "${CONFIGURATION:-Debug}" = "Release" ]; then
  profile=release
  flags+=(--release)
fi

# Xcode exports hundreds of build settings (SDKROOT, CC, *_DEPLOYMENT_TARGET, ...) that would
# point cargo's host build scripts and rquickjs's bindgen at the wrong SDK; a RUSTUP_TOOLCHAIN from
# a global tool manager would override rust-toolchain.toml. Cargo gets a clean environment.
# rquickjs runs bindgen for iOS (no pregenerated bindings); libclang needs the iOS SDK as sysroot.
deployment="${IPHONEOS_DEPLOYMENT_TARGET:-17.0}"
sysroot="$(xcrun --sdk "$platform" --show-sdk-path)"
out="${DERIVED_FILE_DIR:-$root/target/$target/$profile}"
env -i HOME="$HOME" USER="${USER:-}" PATH="$PATH" TERM="${TERM:-dumb}" \
  ${CARGO_HOME:+CARGO_HOME="$CARGO_HOME"} ${RUSTUP_HOME:+RUSTUP_HOME="$RUSTUP_HOME"} \
  ${DEVELOPER_DIR:+DEVELOPER_DIR="$DEVELOPER_DIR"} \
  "BINDGEN_EXTRA_CLANG_ARGS_${target//-/_}=--sysroot=$sysroot" \
  IPHONEOS_DEPLOYMENT_TARGET="$deployment" \
  cargo build --manifest-path "$root/Cargo.toml" -p counter-ios --lib --target "$target" "${flags[@]}"

mkdir -p "$out"
cp "$root/target/$target/$profile/libcounter_ios.a" "$out/libcounter_ios.a"
