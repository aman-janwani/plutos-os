#!/usr/bin/env bash
# Open in Firefox from the real pikko-browser binary (Task 45j). A fake
# `firefox` on PATH records the words it was started with, NUL-separated.
#   menu_runs_firefox_with_the_address  the page's address, and only it, is
#                                       Firefox's one argument (a sign-in
#                                       written into the address is dropped)
#   private_window_goes_private         from a private window: --private-window
#                                       and the address, nothing else
#   not_a_web_page_never_runs_firefox   file:, about: and an "address" that is an
#                                       option ("-P") never start Firefox
#   firefox_missing_says_so             no firefox on PATH: "Firefox isn't
#                                       installed.", and the browser goes on
#   refusal_screen_button_opens_firefox the refusal screen's button: Firefox
#                                       alone, or with the address asked for
# The menu item, the known-sites bar and the refusal screen's button all call
# one function, compat::open_in_firefox (open_firefox for the refusal screen).
# Until Task 45b's window and 45d's menu are on this branch, each case calls
# that function through the test-hooks flag
#   pikko-browser --test-firefox menu|refusal [--private] [ADDRESS]
# and the integration replaces the flag with a click on the item.
# Nothing here needs a display or pikko-labwc.
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
unset RIG_LABWC RIG_TRUSTED

TMP="$(mktemp -d /tmp/cc-browser-firefox.XXXXXX)"
trap 'rm -rf "$TMP"' EXIT

export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
cargo build -q --locked --manifest-path desktop/Cargo.toml -p pikko-browser --features test-hooks
BROWSER="$PWD/desktop/target/debug/pikko-browser"

fail() { echo "FAIL: $*" >&2; exit 1; }

# The fake firefox: each run appends its words to $TMP/got (NUL after each)
# and a line to $TMP/runs.
mkdir -p "$TMP/bin" "$TMP/empty"
cat >"$TMP/bin/firefox" <<EOF
#!/bin/sh
for a in "\$@"; do printf '%s\\0' "\$a"; done >>'$TMP/got'
echo run >>'$TMP/runs'
EOF
chmod 755 "$TMP/bin/firefox"

reset_fake() { rm -f "$TMP/got" "$TMP/runs"; }

# The browser with the fake firefox first on PATH.
browser() { PATH="$TMP/bin:$PATH" "$BROWSER" --test-firefox "$@"; }

# Waits for the fake to have run, and fails unless it ran exactly once.
ran_once() {
  local _ n
  for _ in $(seq 1 100); do
    [ -s "$TMP/runs" ] && break
    sleep 0.1
  done
  [ -s "$TMP/runs" ] || fail "firefox never ran"
  sleep 0.2
  n="$(wc -l <"$TMP/runs")"
  [ "$n" -eq 1 ] || fail "firefox ran $n times"
}

# The fake's words, one per line (call ran_once first).
got() {
  if [ -f "$TMP/got" ]; then tr '\0' '\n' <"$TMP/got"; fi
}

expect_eq() { # GOT WANT WHAT
  [ "$1" = "$2" ] || fail "$3: got [$1], want [$2]"
}

# menu_runs_firefox_with_the_address
reset_fake
browser menu 'https://me:secret@example.com/a b?q=1#top'
ran_once
expect_eq "$(got)" 'https://example.com/a%20b?q=1#top' "menu: the address alone"
if grep -q secret "$TMP/got"; then fail "the sign-in in the address reached Firefox"; fi
echo "ok: menu_runs_firefox_with_the_address"

# private_window_goes_private
reset_fake
browser menu --private 'https://example.com/'
ran_once
expect_eq "$(got)" $'--private-window\nhttps://example.com/' "private: a private window"
echo "ok: private_window_goes_private"

# not_a_web_page_never_runs_firefox
for address in 'file:///etc/passwd' 'about:blank' '-P' '--private-window' 'javascript:alert(1)'; do
  reset_fake
  if out="$(browser menu "$address" 2>&1)"; then
    fail "$address: the browser said it opened Firefox ($out)"
  fi
  sleep 0.3
  if [ -e "$TMP/runs" ]; then fail "$address: firefox ran"; fi
done
echo "ok: not_a_web_page_never_runs_firefox"

# firefox_missing_says_so
reset_fake
if out="$(PATH="$TMP/empty" "$BROWSER" --test-firefox menu 'https://example.com/' 2>&1)"; then
  fail "no firefox, yet the browser said it opened it"
fi
expect_eq "$out" "Firefox isn't installed." "missing firefox"
if out="$(PATH="$TMP/empty" "$BROWSER" --test-firefox menu --private 'https://example.com/' 2>&1)"; then
  fail "no firefox (private), yet the browser said it opened it"
fi
expect_eq "$out" "Firefox isn't installed." "missing firefox (private)"
echo "ok: firefox_missing_says_so"

# refusal_screen_button_opens_firefox
reset_fake
browser refusal
ran_once
expect_eq "$(got)" "" "refusal, no address: Firefox alone"
reset_fake
browser refusal 'https://example.com/asked'
ran_once
expect_eq "$(got)" 'https://example.com/asked' "refusal with the address asked for"
reset_fake
browser refusal --private
ran_once
expect_eq "$(got)" '--private-window' "refusal in a private window"
reset_fake
browser refusal 'file:///etc/passwd'
ran_once
expect_eq "$(got)" "" "refusal with a file address: Firefox alone, never the file"
echo "ok: refusal_screen_button_opens_firefox"
