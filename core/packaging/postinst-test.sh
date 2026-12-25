#!/bin/sh
# Tests debian/postinst with a stand-in systemctl. Run: sh core/packaging/postinst-test.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
postinst="$here/debian/postinst"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() { echo "FAIL: $*"; exit 1; }

mkdir "$work/bin"
cat > "$work/bin/systemctl" <<STUB
#!/bin/sh
echo "\$*" >> "$work/calls"
STUB
chmod +x "$work/bin/systemctl"

run() { : > "$work/calls"; PATH="$work/bin:$PATH" sh "$postinst" "$@" >/dev/null; }

# 1. A first install turns the assistant on for everyone.
run configure
grep -q -- "--global enable pikko-agentd.service" "$work/calls" || fail "a first install did not enable the service"

# 2. An upgrade (or reinstall) keeps the choice the administrator made.
run configure 0.4.0
[ ! -s "$work/calls" ] || fail "an upgrade touched the service: $(cat "$work/calls")"

# 3. Other maintainer-script steps do nothing.
run abort-upgrade 0.4.0
[ ! -s "$work/calls" ] || fail "abort-upgrade touched the service"
echo "ok"
