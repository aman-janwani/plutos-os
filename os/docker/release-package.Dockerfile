# Builds every Pikko package at one version inside Ubuntu 26.04, then installs
# them in a clean ubuntu:26.04 and runs the package tests (plan Task 15). From
# the repository root, on the build machine of each architecture:
#   docker build -f os/docker/release-package.Dockerfile \
#     --build-arg PIKKO_VERSION=0.4.0 -t pikko-release-pkg .
#   docker run --rm -v "$PWD/prev-debs:/prev-debs:ro" pikko-release-pkg
# The test image holds the debs in /debs (the release workflow copies them out).
# Build cache (optional, see docs/ci-build-cache.md): rustc output goes through
# sccache into the GitHub Actions cache. The cache credentials arrive only as
# BuildKit secrets (never build args, never layer content); with none given, or
# if the cache is unreachable, this is the same full build as before.
# Native architecture only: there is no cross build (an arm64 set is built on an
# arm64 machine). Same pinned base as desktop/docker/package.Dockerfile.
# Cargo registry downloads seeded by the caller (--build-context cargoseed=DIR);
# empty when none is given.
FROM scratch AS cargoseed

FROM ubuntu:26.04@sha256:d66b366dac61b575bee2aef07e9c26e8070096fbe84a3d4d3eb0da069b5d76db AS build
ENV DEBIAN_FRONTEND=noninteractive
# deb-src and the labwc build dependencies are for pikko-labwc (SP2), which is
# Ubuntu's labwc source package rebuilt, with Ubuntu's wlroots source (plus
# os/pikko-labwc/wlroots-patches) built into it, so wlroots' build deps too.
RUN sed -i 's/^Types: deb$/Types: deb deb-src/' /etc/apt/sources.list.d/ubuntu.sources \
 && apt-get update \
 && apt-get install -y --no-install-recommends \
      build-essential ca-certificates curl pkg-config file gnupg dpkg-dev \
      quilt devscripts fakeroot \
      grub-common fonts-inter librsvg2-bin \
      libgtk-4-dev libgtk4-layer-shell-dev libwebkitgtk-6.0-dev libvte-2.91-gtk4-dev libflatpak-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev libheif-dev \
      libpam0g-dev libclang-dev libgcr-3-dev \
      nodejs npm \
 && apt-get build-dep -y labwc wlroots \
 && rm -rf /var/lib/apt/lists/*
RUN curl --proto '=https' --tlsv1.2 -sSf --retry 5 --retry-all-errors --connect-timeout 30 https://sh.rustup.rs -o /tmp/rustup.sh \
      && sh /tmp/rustup.sh -y --profile minimal --default-toolchain 1.93.1
ENV PATH=/root/.cargo/bin:$PATH
COPY --from=cargoseed / /root/.cargo/
# sccache, a pinned release verified by checksum.
# Kept off PATH on purpose: meson and cmake use sccache as a C compiler launcher
# when they find it, which would route the labwc build through it.
RUN set -eu; mkdir -p /opt/sccache; case "$(uname -m)" in \
      x86_64) a=x86_64; sum=178e37c0b0d48f8f95f72b6ea9e1f2c1327be93822dc98de36d25c851dc65c80 ;; \
      aarch64) a=aarch64; sum=3665b29aa28a6bf40eb13cbc559a0597822d3cf6c868015de1dacd8372266918 ;; \
      *) echo "no sccache for $(uname -m)" >&2; exit 1 ;; esac; \
    f="sccache-v0.21.0-$a-unknown-linux-musl.tar.gz"; \
    curl --proto '=https' --tlsv1.2 -sSfL --retry 5 --retry-all-errors -o "/tmp/$f" "https://github.com/mozilla/sccache/releases/download/v0.21.0/$f"; \
    echo "$sum  /tmp/$f" | sha256sum -c -; \
    tar -xzf "/tmp/$f" -C /opt/sccache --strip-components=1 "sccache-v0.21.0-$a-unknown-linux-musl/sccache"; \
    rm "/tmp/$f"; /opt/sccache/sccache --version
COPY os/docker/sccache-env.sh /usr/local/bin/sccache-env.sh
RUN --mount=type=secret,id=actions_cache_url --mount=type=secret,id=actions_results_url --mount=type=secret,id=actions_runtime_token \
    . /usr/local/bin/sccache-env.sh && cargo install cargo-deb --version ~2.12 --locked; rc=$?; sccache_env_stop; exit $rc
WORKDIR /src
COPY core/ core/
COPY desktop/ desktop/
COPY os/ os/
COPY brand/ brand/
# The release tag's version (without the leading v), the same for every package (R6).
ARG PIKKO_VERSION
# The Pikko apt site's PUBLIC keyring, so pikko-os-image can ship an enabled apt
# source. Empty on a pre-release or development build (the source ships disabled).
ARG PIKKO_APT_KEYRING_FILE=
RUN --mount=type=secret,id=actions_cache_url --mount=type=secret,id=actions_results_url --mount=type=secret,id=actions_runtime_token \
    . /usr/local/bin/sccache-env.sh \
 && test -n "$PIKKO_VERSION" \
 && PIKKO_APT_KEYRING="${PIKKO_APT_KEYRING_FILE:+/src/$PIKKO_APT_KEYRING_FILE}" \
    bash os/docker/release-build.sh "$PIKKO_VERSION" /out; rc=$?; sccache_env_stop; exit $rc

FROM ubuntu:26.04@sha256:d66b366dac61b575bee2aef07e9c26e8070096fbe84a3d4d3eb0da069b5d76db AS test
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update \
 && apt-get install -y --no-install-recommends binutils dpkg-dev apt-utils ca-certificates \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /out/ /debs/
COPY os/docker/release-package-test.sh /release-package-test.sh
CMD ["bash", "/release-package-test.sh"]
