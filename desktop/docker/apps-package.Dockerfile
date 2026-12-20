# Builds the pikko, pikko-desktop, pikko-apps and pikko-browser .debs inside Ubuntu 26.04,
# then installs and tests them in a clean image (desktop/docker/apps-package-test.sh).
# From the repository root:
#   docker build -f desktop/docker/apps-package.Dockerfile -t pikko-apps-pkg .
#   docker run --rm pikko-apps-pkg
# The test image holds the debs in /debs (CI copies them out and uploads them).
# Same pinned base as package.Dockerfile.
FROM ubuntu:26.04@sha256:d66b366dac61b575bee2aef07e9c26e8070096fbe84a3d4d3eb0da069b5d76db AS build
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      build-essential ca-certificates curl pkg-config \
      libgtk-4-dev libgtk4-layer-shell-dev libwebkitgtk-6.0-dev libvte-2.91-gtk4-dev libflatpak-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libheif-dev \
      libpam0g-dev libclang-dev libgcr-3-dev \
      nodejs npm dpkg-dev zip \
 && rm -rf /var/lib/apt/lists/*
RUN curl --proto '=https' --tlsv1.2 -sSf --retry 5 --retry-all-errors --connect-timeout 30 https://sh.rustup.rs -o /tmp/rustup.sh \
      && sh /tmp/rustup.sh -y --profile minimal --default-toolchain 1.93.1
ENV PATH=/root/.cargo/bin:$PATH
RUN cargo install cargo-deb --version ~2.12 --locked
# sccache, a compiler cache, on the pikko-box runners only: ci.yml passes
# PIKKO_SCCACHE=1 there, and the cache is a BuildKit cache mount that stays on
# that computer (10 GB at most, one per package, one build at a time). Without it
# (GitHub's runners, a local build) nothing is installed and nothing changes.
# The cache only skips compiling what was compiled before with the same
# source, flags and paths, so the packages are the same either way.
# PIKKO_CARGO_JOBS caps cargo's parallel jobs there (the computer is shared;
# BuildKit can't cap a build's memory), and the build prints the most memory
# it used.
ARG PIKKO_SCCACHE=
ARG PIKKO_CARGO_JOBS=
RUN if [ -n "$PIKKO_SCCACHE" ]; then \
      v=0.20.1 a="$(uname -m)"; \
      case "$a" in \
        x86_64) sum=c9f6c5a3ae84d9da0956b28c357a365827bda33f3383647fc0b67484c74a5ea9 ;; \
        aarch64) sum=505324daad5fcbb1a3cab5d57d26ef42baf4d10b236df7de93a008196f1f2230 ;; \
      esac; \
      curl -fsSL --retry 5 --retry-all-errors --connect-timeout 30 -o /tmp/sccache.tgz \
        "https://github.com/mozilla/sccache/releases/download/v$v/sccache-v$v-$a-unknown-linux-musl.tar.gz" \
      && echo "$sum  /tmp/sccache.tgz" | sha256sum -c - \
      && tar -xzf /tmp/sccache.tgz -C /tmp \
      && install -m 755 "/tmp/sccache-v$v-$a-unknown-linux-musl/sccache" /usr/local/bin/sccache \
      && rm -rf /tmp/sccache.tgz "/tmp/sccache-v$v-$a-unknown-linux-musl"; \
    fi
WORKDIR /src
COPY core/ core/
COPY desktop/ desktop/
# The shell reads the labwc protocol files; the app host links the os crates.
COPY os/ os/
# pikko (agentd and the pikko command), which pikko-desktop depends on.
RUN --mount=type=cache,id=pikko-sccache-apps,target=/sccache,sharing=locked \
    if [ -n "$PIKKO_SCCACHE" ]; then export RUSTC_WRAPPER=sccache SCCACHE_DIR=/sccache SCCACHE_CACHE_SIZE=10G; fi \
 && if [ -n "$PIKKO_CARGO_JOBS" ]; then export CARGO_BUILD_JOBS="$PIKKO_CARGO_JOBS"; fi \
 && cargo build --release --locked --manifest-path core/Cargo.toml -p agentd -p pikko-link -p pikko-cli -p pikko-input-helper -p pikko-export -p pikko-appsrc-helper -p pikko-browser-host \
 && cargo deb --manifest-path core/Cargo.toml -p agentd --no-build --output /out/ \
 && if [ -n "$PIKKO_SCCACHE" ]; then sccache --show-stats | grep -E "^(Compile requests|Cache hits|Cache misses) " || true; sccache --stop-server >/dev/null 2>&1 || true; echo "memory peak: $(( $(cat /sys/fs/cgroup/memory.peak 2>/dev/null || echo 0) / 1048576 )) MB"; fi
# The shipped crates only: never rig-probe, never the test-hooks feature.
# The UI is built once (npm ci, node build.mjs); the shell, the app host and the
# Camera embed it, and their build.rs scripts would otherwise run npm in the
# same folder at once.
RUN cd desktop/ui && npm ci && node build.mjs
ENV PIKKO_UI_DIST=/src/desktop/ui/dist
# Then Plutos Browser's tracker list, EasyPrivacy (ADR-0037): fetched at its
# pinned version and checked by its sha256 (easyprivacy.sh) before pikko-apps
# is packed.
RUN --mount=type=cache,id=pikko-sccache-apps,target=/sccache,sharing=locked \
    if [ -n "$PIKKO_SCCACHE" ]; then export RUSTC_WRAPPER=sccache SCCACHE_DIR=/sccache SCCACHE_CACHE_SIZE=10G; fi \
 && if [ -n "$PIKKO_CARGO_JOBS" ]; then export CARGO_BUILD_JOBS="$PIKKO_CARGO_JOBS"; fi \
 && cargo build --release --locked --manifest-path desktop/Cargo.toml \
      -p pikko-shell -p pikko-session -p pikko-app-host -p pikko-terminal -p pikko-ringer -p pikko-camera -p pikko-camera-core -p pikko-browser -p pikko-browser-pages \
 && desktop/apps/browser/data/easyprivacy/easyprivacy.sh build desktop/target/tracker-list \
 && cargo deb --manifest-path desktop/Cargo.toml -p pikko-shell --no-build --output /out/ \
 && cargo deb --manifest-path desktop/Cargo.toml -p pikko-app-host --no-build --output /out/ \
 && if [ -n "$PIKKO_SCCACHE" ]; then sccache --show-stats | grep -E "^(Compile requests|Cache hits|Cache misses) " || true; sccache --stop-server >/dev/null 2>&1 || true; echo "memory peak: $(( $(cat /sys/fs/cgroup/memory.peak 2>/dev/null || echo 0) / 1048576 )) MB"; fi
# pikko-browser: the add-ons, the Firefox policy and the native-messaging host
# (no Firefox is built or needed).
RUN desktop/browser/build-deb.sh /out/

FROM ubuntu:26.04@sha256:d66b366dac61b575bee2aef07e9c26e8070096fbe84a3d4d3eb0da069b5d76db AS test
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      apparmor binutils desktop-file-utils gstreamer1.0-tools libglib2.0-bin lintian procps python3 xxd \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /out/ /debs/
COPY desktop/docker/apps-package-test.sh /apps-package-test.sh
CMD ["bash", "/apps-package-test.sh"]
