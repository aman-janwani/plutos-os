# The rig with Firefox ESR and Plutos's add-on and native host, as the
# pikko-browser package installs them, for t_pap_web.sh (Task 44g). ESR, as in
# firefox.Dockerfile: the add-on here is unsigned, and only ESR, Developer
# Edition and Nightly can be told to load an unsigned add-on. The package comes
# from the pikko-firefox image (firefox.Dockerfile), built from the same tree.
# The context is the repository:
#   desktop/docker/rig-run.sh true                       # the pikko-rig image
#   docker build -f desktop/docker/firefox.Dockerfile -t pikko-firefox .
#   docker build -f desktop/docker/cc-tests/web.Dockerfile -t pikko-rig-web .
#   RIG_IMAGE=pikko-rig-web desktop/docker/rig-run.sh desktop/docker/cc-tests/run.sh pap_web
FROM pikko-firefox AS ff

FROM pikko-rig
COPY os/image/apt/packages.mozilla.org.asc os/image/apt/mozilla.fingerprint os/image/apt/mozilla.sources /tmp/mozilla/
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates gnupg \
 && want="$(tr -d '[:space:]' </tmp/mozilla/mozilla.fingerprint)" \
 && got="$(gpg --batch --with-colons --show-keys /tmp/mozilla/packages.mozilla.org.asc 2>/dev/null | awk -F: '/^fpr:/ { print $10; exit }')" \
 && { [ -n "$want" ] && [ "$got" = "$want" ] || { echo "Mozilla key fingerprint is '$got', pinned '$want'" >&2; exit 1; }; } \
 && install -D -m 644 /tmp/mozilla/packages.mozilla.org.asc /usr/share/keyrings/packages.mozilla.org.asc \
 && install -m 644 /tmp/mozilla/mozilla.sources /etc/apt/sources.list.d/mozilla.sources \
 && apt-get update && apt-get install -y --no-install-recommends firefox-esr python3-websocket \
 && rm -rf /var/lib/apt/lists/* /tmp/mozilla
COPY --from=ff /debs/ /tmp/debs/
RUN dpkg -i /tmp/debs/pikko-browser_*.deb && rm -rf /tmp/debs
