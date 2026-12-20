# The rig with Mozilla's Firefox, as the Plutos image ships it (Mozilla's apt
# repository, key pinned; never Ubuntu's snap shim), for
# browser_firefox_real.sh. Built from the rig image rig-run.sh made; the
# context is os/image/apt:
#   docker build -t pikko-rig-ff -f desktop/docker/cc-tests/firefox-real.Dockerfile os/image/apt
#   RIG_IMAGE=pikko-rig-ff desktop/docker/rig-run.sh bash desktop/docker/cc-tests/browser_firefox_real.sh
FROM pikko-rig
COPY packages.mozilla.org.asc mozilla.fingerprint mozilla.sources pikko-firefox-from-mozilla.pref /tmp/mozilla/
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates gnupg \
 && want="$(tr -d '[:space:]' </tmp/mozilla/mozilla.fingerprint)" \
 && got="$(gpg --batch --with-colons --show-keys /tmp/mozilla/packages.mozilla.org.asc 2>/dev/null | awk -F: '/^fpr:/ { print $10; exit }')" \
 && { [ -n "$want" ] && [ "$got" = "$want" ] || { echo "Mozilla key fingerprint is '$got', pinned '$want'" >&2; exit 1; }; } \
 && install -D -m 644 /tmp/mozilla/packages.mozilla.org.asc /usr/share/keyrings/packages.mozilla.org.asc \
 && install -m 644 /tmp/mozilla/mozilla.sources /etc/apt/sources.list.d/mozilla.sources \
 && install -m 644 /tmp/mozilla/pikko-firefox-from-mozilla.pref /etc/apt/preferences.d/pikko-firefox-from-mozilla.pref \
 && apt-get update && apt-get install -y --no-install-recommends firefox \
 && rm -rf /var/lib/apt/lists/* /tmp/mozilla
