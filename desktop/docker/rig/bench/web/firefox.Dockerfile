# The web bench's image (Task 44h): the rig with Firefox ESR from Mozilla's
# apt repository (key pinned, as the Plutos image does), and the folders the
# pikko-browser package installs into, made the rig user's, so run_web.sh can
# put this checkout's native host, add-on and policy there itself.
#
# ESR, not the release Firefox the image ships: the add-on here is unsigned
# (no signing keys outside the release workflow), and only ESR, Developer
# Edition and Nightly can be told to load an unsigned add-on. The policy,
# add-on and native-messaging paths are the same (desktop/docker/firefox.Dockerfile
# makes the same choice). Built from the rig image rig-run.sh made; the
# context is os/image/apt:
#   docker build -t pikko-rig-webbench -f desktop/docker/rig/bench/web/firefox.Dockerfile os/image/apt
#   RIG_IMAGE=pikko-rig-webbench desktop/docker/rig-run.sh desktop/docker/rig/bench/web/run_web.sh
FROM pikko-rig
COPY packages.mozilla.org.asc mozilla.fingerprint mozilla.sources /tmp/mozilla/
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates gnupg zip \
 && want="$(tr -d '[:space:]' </tmp/mozilla/mozilla.fingerprint)" \
 && got="$(gpg --batch --with-colons --show-keys /tmp/mozilla/packages.mozilla.org.asc 2>/dev/null | awk -F: '/^fpr:/ { print $10; exit }')" \
 && { [ -n "$want" ] && [ "$got" = "$want" ] || { echo "Mozilla key fingerprint is '$got', pinned '$want'" >&2; exit 1; }; } \
 && install -D -m 644 /tmp/mozilla/packages.mozilla.org.asc /usr/share/keyrings/packages.mozilla.org.asc \
 && install -m 644 /tmp/mozilla/mozilla.sources /etc/apt/sources.list.d/mozilla.sources \
 && apt-get update && apt-get install -y --no-install-recommends firefox-esr \
 && rm -rf /var/lib/apt/lists/* /tmp/mozilla
# Where the pikko-browser package puts the host, its manifest, the add-ons
# and the policy: here the rig user's, for this checkout's builds.
RUN install -d -o ubuntu -g ubuntu /usr/libexec/pikko /usr/lib/mozilla/native-messaging-hosts \
      /usr/share/pikko/firefox /etc/firefox/policies
