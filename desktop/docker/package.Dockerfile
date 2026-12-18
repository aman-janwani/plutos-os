# Builds the pikko and pikko-desktop .debs inside Ubuntu 26.04, then installs
# and tests them in a clean image (desktop/docker/package-test.sh). From the
# repository root:
#   docker build -f desktop/docker/package.Dockerfile -t pikko-desktop-pkg .
#   docker run --rm pikko-desktop-pkg
#   docker run --rm pikko-desktop-pkg bash /pikko-greeter-package-test.sh
# The test image holds the debs in /debs (CI copies them out and uploads them).
# Pinned, as ui.Dockerfile's base is (the same digest).
FROM ubuntu:26.04@sha256:d66b366dac61b575bee2aef07e9c26e8070096fbe84a3d4d3eb0da069b5d76db AS build
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      build-essential ca-certificates curl pkg-config \
      libgtk-4-dev libgtk4-layer-shell-dev libwebkitgtk-6.0-dev libflatpak-dev \
      libpam0g-dev libclang-dev libgcr-3-dev \
      nodejs npm \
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
# The shell builds pikko-wl-protocols, whose bindings read the labwc protocol
# XML files, and the app host links the os crates (convert, hwcheck, core).
COPY os/ os/
# pikko (agentd and the pikko command), which pikko-desktop depends on.
RUN --mount=type=cache,id=pikko-sccache-desktop,target=/sccache,sharing=locked \
    if [ -n "$PIKKO_SCCACHE" ]; then export RUSTC_WRAPPER=sccache SCCACHE_DIR=/sccache SCCACHE_CACHE_SIZE=10G; fi \
 && if [ -n "$PIKKO_CARGO_JOBS" ]; then export CARGO_BUILD_JOBS="$PIKKO_CARGO_JOBS"; fi \
 && cargo build --release --locked --manifest-path core/Cargo.toml -p agentd -p pikko-link -p pikko-cli -p pikko-input-helper -p pikko-export -p pikko-appsrc-helper \
 && cargo deb --manifest-path core/Cargo.toml -p agentd --no-build --output /out/ \
 && if [ -n "$PIKKO_SCCACHE" ]; then sccache --show-stats | grep -E "^(Compile requests|Cache hits|Cache misses) " || true; sccache --stop-server >/dev/null 2>&1 || true; echo "memory peak: $(( $(cat /sys/fs/cgroup/memory.peak 2>/dev/null || echo 0) / 1048576 )) MB"; fi
# The shipped crates only: never rig-probe, never the test-hooks feature.
# The UI is built once, here: three crates (shell, greeter, lock) embed it, and
# their build.rs scripts would otherwise run `npm ci` in the same folder at once.
RUN cd desktop/ui && npm ci && node build.mjs
ENV PIKKO_UI_DIST=/src/desktop/ui/dist
# pikko-greeter (the greeter, the lock screen and the greetd files) is the second package.
RUN --mount=type=cache,id=pikko-sccache-desktop,target=/sccache,sharing=locked \
    if [ -n "$PIKKO_SCCACHE" ]; then export RUSTC_WRAPPER=sccache SCCACHE_DIR=/sccache SCCACHE_CACHE_SIZE=10G; fi \
 && if [ -n "$PIKKO_CARGO_JOBS" ]; then export CARGO_BUILD_JOBS="$PIKKO_CARGO_JOBS"; fi \
 && cargo build --release --locked --manifest-path desktop/Cargo.toml -p pikko-shell -p pikko-session -p pikko-greeter -p pikko-lock \
 && cargo deb --manifest-path desktop/Cargo.toml -p pikko-shell --no-build --output /out/ \
 && cargo deb --manifest-path desktop/Cargo.toml -p pikko-greeter --no-build --output /out/ \
 && if [ -n "$PIKKO_SCCACHE" ]; then sccache --show-stats | grep -E "^(Compile requests|Cache hits|Cache misses) " || true; sccache --stop-server >/dev/null 2>&1 || true; echo "memory peak: $(( $(cat /sys/fs/cgroup/memory.peak 2>/dev/null || echo 0) / 1048576 )) MB"; fi

FROM ubuntu:26.04@sha256:d66b366dac61b575bee2aef07e9c26e8070096fbe84a3d4d3eb0da069b5d76db AS test
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      binutils desktop-file-utils libglib2.0-bin lintian procps python3 systemd dpkg-dev \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /out/ /debs/
# The UI build pikko-shell embedded (package-test.sh checks it has no test page).
COPY --from=build /src/desktop/ui/dist/ /ui-dist/
COPY desktop/docker/package-test.sh /package-test.sh
COPY desktop/docker/pikko-greeter-package-test.sh /pikko-greeter-package-test.sh
# Each test starts from the clean image's state: the greeter test runs second
# and installs greetd itself, so it runs in a fresh container (see ci.yml).
CMD ["bash", "/package-test.sh"]
