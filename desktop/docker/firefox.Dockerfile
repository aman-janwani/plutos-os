# Plutos's Firefox files against a real Firefox (CI desktop-firefox; tools/full-test.sh firefox):
# the pikko-browser .deb is built and installed, then desktop/docker/firefox-test.py
# starts Firefox headless and checks the policy, both add-ons, the native-messaging host,
# and the page tools as a PAP provider (Task 44d) against a stand-in for the helper.
#   docker build -f desktop/docker/firefox.Dockerfile -t pikko-firefox . && docker run --rm pikko-firefox
FROM ubuntu:26.04 AS build
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl build-essential pkg-config libxkbcommon-dev libflatpak-dev && rm -rf /var/lib/apt/lists/*
RUN curl -sSf --retry 5 --retry-all-errors --connect-timeout 30 https://sh.rustup.rs -o /tmp/rustup.sh && sh /tmp/rustup.sh -y --profile minimal --default-toolchain 1.93.1
ENV PATH=/root/.cargo/bin:$PATH
# The tree keeps its layout (the input helper's bindings read the protocols folder).
COPY os/pikko-labwc/protocols/ /src/os/pikko-labwc/protocols/
COPY core/ /src/core/
WORKDIR /src/core
RUN cargo build --release --locked -p pikko-browser-host

# The add-on's PAP scripts (TypeScript, bundled with the UI's lib/pap and not
# minified): desktop/ui/dist-addon/pap.
FROM ubuntu:26.04 AS addon
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates nodejs npm && rm -rf /var/lib/apt/lists/*
WORKDIR /src/desktop/ui
COPY desktop/ui/package.json desktop/ui/package-lock.json /src/desktop/ui/
RUN npm ci
COPY desktop/ui/build.mjs desktop/ui/tsconfig.json /src/desktop/ui/
COPY desktop/ui/src/ /src/desktop/ui/src/
COPY desktop/browser/extension/ /src/desktop/browser/extension/
RUN PIKKO_UI_ONLY=addon node build.mjs

FROM ubuntu:26.04 AS test
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates gnupg dpkg-dev zip unzip python3 python3-websocket && rm -rf /var/lib/apt/lists/*
# Mozilla's apt repository, with the key whose fingerprint is pinned in the repository
# (as the image does: os/image/build-iso.sh, os/packaging/build-debs.sh).
# Firefox ESR, not the release Firefox the image ships: the add-ons here are unsigned
# (CI has no signing keys), and only ESR, Developer Edition and Nightly can be told
# to load unsigned add-ons. The policy, add-on and native-messaging paths are the same.
COPY os/image/apt/packages.mozilla.org.asc os/image/apt/mozilla.fingerprint os/image/apt/mozilla.sources /tmp/mozilla/
RUN want="$(tr -d '[:space:]' </tmp/mozilla/mozilla.fingerprint)" \
 && got="$(gpg --batch --with-colons --show-keys /tmp/mozilla/packages.mozilla.org.asc 2>/dev/null | awk -F: '/^fpr:/ { print $10; exit }')" \
 && { [ -n "$want" ] && [ "$got" = "$want" ] || { echo "Mozilla key fingerprint is '$got', pinned '$want'" >&2; exit 1; }; } \
 && install -D -m 644 /tmp/mozilla/packages.mozilla.org.asc /usr/share/keyrings/packages.mozilla.org.asc \
 && install -m 644 /tmp/mozilla/mozilla.sources /etc/apt/sources.list.d/mozilla.sources \
 && apt-get update && apt-get install -y --no-install-recommends firefox-esr && rm -rf /var/lib/apt/lists/* /tmp/mozilla
COPY desktop/browser/ /src/desktop/browser/
COPY --from=build /src/core/target/release/pikko-browser-host /src/core/target/release/pikko-browser-host
COPY --from=addon /src/desktop/ui/dist-addon/ /src/desktop/ui/dist-addon/
WORKDIR /src
RUN desktop/browser/build-deb.sh /debs && dpkg -i /debs/pikko-browser_*.deb
COPY desktop/docker/firefox-test.py /firefox-test.py
RUN useradd -m tester
USER tester
WORKDIR /home/tester
CMD ["python3", "-I", "/firefox-test.py"]
