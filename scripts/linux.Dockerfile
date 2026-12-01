# A Linux box like CI's ubuntu runners, for building and testing effect-rune on a Mac (Docker or
# OrbStack; on Apple silicon it is arm64 Linux, i.e. the linux-arm64-gnu target). See
# CONTRIBUTING.md, "Linux in Docker".
#
#   docker build -t effect-rune-linux -f scripts/linux.Dockerfile scripts
#   scripts/linux.sh cargo test
#
# --build-arg UBUNTU=22.04 matches the release builds (glibc 2.35, the runner's floor).
ARG UBUNTU=24.04
FROM ubuntu:${UBUNTU}

ENV DEBIAN_FRONTEND=noninteractive
SHELL ["/bin/bash", "-o", "pipefail", "-c"]
# Rune's Linux needs: libxkbcommon (winit's keyboard, linked); Vulkan (wgpu's only Linux backend)
# with Mesa's lavapipe, the software driver headless runs use where there is no GPU; fontconfig
# and a font, for system font discovery. The X11 libraries (loaded at runtime, not linked) and
# Xvfb are for a windowed run: `xvfb-run -a target/release/effect-rune-runner app.js`.
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential ca-certificates curl git pkg-config unzip xz-utils \
      libxkbcommon-dev libxkbcommon-x11-0 libvulkan1 mesa-vulkan-drivers \
      libfontconfig1 fonts-dejavu-core \
      libx11-6 libx11-xcb1 libxcursor1 libxi6 libxrandr2 xvfb xauth x11-apps \
    && rm -rf /var/lib/apt/lists/*

ARG RUST=1.99.1
ARG BUN=1.3.14
ARG NODE=24.11.1
ENV RUSTUP_HOME=/opt/rustup CARGO_HOME=/opt/cargo PATH=/opt/cargo/bin:/opt/bun/bin:/opt/node/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "$RUST" \
      --component rustfmt,clippy
RUN curl -fsSL https://bun.sh/install | BUN_INSTALL=/opt/bun bash -s "bun-v$BUN"
RUN arch=$(uname -m | sed 's/x86_64/x64/;s/aarch64/arm64/') \
    && mkdir -p /opt/node \
    && curl -fsSL https://nodejs.org/dist/v$NODE/node-v$NODE-linux-$arch.tar.xz \
       | tar -xJ -C /opt/node --strip-components=1
WORKDIR /work
