#!/usr/bin/env bash
# Runs a command in this checkout inside the Linux image (scripts/linux.Dockerfile), e.g.
#
#   scripts/linux.sh bash -c 'bun install && cargo test'
#
# The checkout is mounted at /work. Linux's target/, every node_modules and Cargo's caches live
# in Docker volumes, so the Mac's builds and installs are not touched.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
image=${EFFECT_RUNE_LINUX_IMAGE:-effect-rune-linux}
volumes=(
  -v "$root:/work"
  -v effect-rune-linux-target:/work/target
  -v effect-rune-linux-cargo-git:/opt/cargo/git
  -v effect-rune-linux-cargo-registry:/opt/cargo/registry
)
# Every folder bun installs into: the root and each workspace.
for d in "" packages/effect-rune examples/counter examples/presets examples/form examples/feed \
  examples/todo-ts; do
  name=effect-rune-linux-nm-$(echo "${d:-root}" | tr '/' '-')
  volumes+=(-v "$name:/work/${d:+$d/}node_modules")
done
tty=-i
[ -t 0 ] && tty=-it
exec docker run --rm "$tty" "${volumes[@]}" -e CARGO_TERM_COLOR=never "$image" "$@"
