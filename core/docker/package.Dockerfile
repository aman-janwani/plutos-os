# Builds the pikko .deb inside Ubuntu 26.04, then installs and tests it in a clean image.
FROM ubuntu:26.04 AS build
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl build-essential pkg-config libxkbcommon-dev libflatpak-dev && rm -rf /var/lib/apt/lists/*
RUN curl -sSf --retry 5 --retry-all-errors --connect-timeout 30 https://sh.rustup.rs -o /tmp/rustup.sh && sh /tmp/rustup.sh -y --profile minimal --default-toolchain 1.93.1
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
# The helper's Wayland bindings read os/pikko-labwc/protocols/*.xml, so the
# tree keeps its layout.
COPY os/pikko-labwc/protocols/ /src/os/pikko-labwc/protocols/
COPY core/ /src/core/
WORKDIR /src/core
RUN --mount=type=cache,id=pikko-sccache-core,target=/sccache,sharing=locked \
    if [ -n "$PIKKO_SCCACHE" ]; then export RUSTC_WRAPPER=sccache SCCACHE_DIR=/sccache SCCACHE_CACHE_SIZE=10G; fi \
 && if [ -n "$PIKKO_CARGO_JOBS" ]; then export CARGO_BUILD_JOBS="$PIKKO_CARGO_JOBS"; fi \
 && cargo build --release --workspace && cargo deb -p agentd --no-build --output /out/ \
 && if [ -n "$PIKKO_SCCACHE" ]; then sccache --show-stats | grep -E "^(Compile requests|Cache hits|Cache misses) " || true; sccache --stop-server >/dev/null 2>&1 || true; echo "memory peak: $(( $(cat /sys/fs/cgroup/memory.peak 2>/dev/null || echo 0) / 1048576 )) MB"; fi

FROM ubuntu:26.04 AS test
RUN apt-get update && apt-get install -y --no-install-recommends systemd procps sudo binutils && rm -rf /var/lib/apt/lists/*
COPY --from=build /out/ /debs/
COPY core/docker/package-test.sh /package-test.sh
CMD ["sh", "/package-test.sh"]
