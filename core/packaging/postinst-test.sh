#!/bin/sh
# Tests debian/postinst and prerm with a stand-in systemctl.
# Run: sh core/packaging/postinst-test.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() { echo "FAIL: $*"; exit 1; }

mkdir "$work/bin"
cat > "$work/bin/systemctl" <<STUB
#!/bin/sh
echo "\$*" >> "$work/calls"
STUB
chmod +x "$work/bin/systemctl"

PIKKO_PKG_STATE_DIR="$work/state"
export PIKKO_PKG_STATE_DIR
run() {
    script=$1
    shift
    : > "$work/calls"
    PATH="$work/bin:$PATH" sh "$here/debian/$script" "$@" >/dev/null
}
enabled() { grep -q -- "--global enable pikko-agentd.service" "$work/calls"; }

# 1. A first install turns the assistant on for everyone.
run postinst configure
enabled || fail "a first install did not enable the service"

# 2. An upgrade (or reinstall) keeps the choice the administrator made.
run postinst configure 0.4.0
[ ! -s "$work/calls" ] || fail "an upgrade touched the service: $(cat "$work/calls")"

# 3. Other maintainer-script steps do nothing.
run postinst abort-upgrade 0.4.0
[ ! -s "$work/calls" ] || fail "abort-upgrade touched the service"

# 4. An upgrade's prerm leaves the service alone.
run prerm upgrade 0.4.1
[ ! -s "$work/calls" ] || fail "an upgrade's prerm touched the service"

# 5. Remove, then install again: the config files stay, so the install has a
# previous version, but the disable was the package's own: turn it back on.
run prerm remove
grep -q -- "--global disable pikko-agentd.service" "$work/calls" || fail "remove did not disable the service"
run postinst configure 0.4.0
enabled || fail "installing again after a remove left the assistant off"
[ ! -e "$PIKKO_PKG_STATE_DIR/disabled-by-package" ] || fail "the marker was not cleared"
# ...and the next upgrade is left alone again.
run postinst configure 0.4.1
[ ! -s "$work/calls" ] || fail "the upgrade after a reinstall touched the service"
echo "ok"
