#!/usr/bin/env bash
# The Rust tests and clippy for the crates that link GTK, WebKit or Wayland
# (pikko-session, pikko-web-host, pikko-shell, pikko-browser, ...), which only
# build here. CI's
# desktop-session job runs it; locally:
#   desktop/docker/ui-run.sh npm run build:test
#   desktop/docker/rig-run.sh desktop/docker/rig/cargo-tests.sh
# The rig has no npm, so pikko-shell embeds the prebuilt desktop/ui/dist.
# pikko-web-host's and pikko-browser's WebKit tests need a display: they run under the rig's
# headless labwc. Clippy runs with and without the test-hooks feature (the
# rig builds the shell and the session with it; packages never do).
# shellcheck source-path=SCRIPTDIR
set -euo pipefail
cd "$(dirname "$0")/../../.."
# shellcheck source=rig.sh
. desktop/docker/rig/rig.sh
# shellcheck source=../session-tests/shell.sh
. desktop/docker/session-tests/shell.sh
shell_ui_ready

M=(--manifest-path desktop/Cargo.toml --locked)
CRATES=(-p pikko-session -p pikko-web-host -p pikko-shell -p pikko-app-host -p pikko-terminal -p pikko-browser)
# pikko-terminal without test-hooks has methods only the hooks use (dead code);
# it is linted with them below.
cargo clippy "${M[@]}" -p pikko-session -p pikko-web-host -p pikko-shell -p pikko-app-host -p pikko-browser --all-targets -- -D warnings
cargo clippy "${M[@]}" -p pikko-shell -p pikko-session -p pikko-web-host -p pikko-app-host -p pikko-terminal -p pikko-browser --features \
  pikko-shell/test-hooks,pikko-session/test-hooks,pikko-web-host/test-hooks,pikko-app-host/test-hooks,pikko-terminal/test-hooks,pikko-browser/test-hooks --all-targets -- -D warnings

trap rig_down EXIT
rig_up
cargo test "${M[@]}" "${CRATES[@]}"
echo "RIG CARGO TESTS PASSED"
