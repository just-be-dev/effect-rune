#!/usr/bin/env bash
# Takes one headless screenshot: shots/run.sh <name> <at-seconds>, driven by shots/<name>.json
# (Rune's --script format). Needs a debug runner (cargo build -p effect-rune-runner). The app's data
# folders live under a fresh temp dir, so your real notes are never touched.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
name="$1"; at="${2:-4}"; out="${OUT:-$here/out}"
mkdir -p "$out"
root="$(mktemp -d)"; trap 'rm -rf "$root"' EXIT
cd "$here/.."
RUNE_DIRS_ROOT="$root" bun ../../packages/effect-rune/cli/main.js run main.ts -- \
  --script "shots/$name.json" --snap "$out/$name.png" --realtime --at "$at" --scale 2
