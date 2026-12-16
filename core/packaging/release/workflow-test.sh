#!/bin/sh
# Checks that release.yml fails closed: a tag that doesn't match the version
# stops the run, and nothing is published as Latest without a clear verdict.
# Run from anywhere: sh core/packaging/release/workflow-test.sh
set -eu
root=$(cd "$(dirname "$0")/../../.." && pwd)
wf="$root/.github/workflows/release.yml"
phase="$root/.github/workflows/phase.yml"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() { echo "FAIL: $*"; exit 1; }

# 1. Every run step uses bash with -eo pipefail (GitHub's "shell: bash").
awk '/^defaults:/ { d = 1; next } d && /^  run:/ { r = 1; next } d && r && /^    shell: bash[ \t]*$/ { ok = 1 } /^[a-z]/ { d = 0; r = 0 } END { exit !ok }' "$wf" \
    || fail "release.yml has no top-level defaults.run.shell: bash"

# 2. The tag check step, run exactly as written, stops on a mismatch and
#    writes no outputs; on a match it writes version and prerelease.
cmd=$(awk '/^      - id: check[ \t]*$/ { f = 1; next } f && /^        run: / { sub(/^        run: /, ""); print; exit }' "$wf")
[ -n "$cmd" ] || fail "no single-line run for the 'check' step"
version=$(sh "$root/core/packaging/release/check-tag.sh" "v$(awk -F'"' '/^\[workspace.package\]/ { p = 1 } p && /^version/ { print $2; exit }' "$root/core/Cargo.toml")" "$root/core/Cargo.toml" | sed -n 's/^version=//p')
run_step() {
    : > "$work/out"
    (cd "$root" && GITHUB_REF_NAME=$1 GITHUB_OUTPUT="$work/out" RUNNER_TEMP="$work" bash -e -o pipefail -c "$cmd") >/dev/null 2>&1
}
if run_step v999.0.0; then fail "a mismatched tag passed the check step"; fi
[ ! -s "$work/out" ] || fail "a mismatched tag still wrote outputs: $(cat "$work/out")"
run_step "v$version" || fail "the matching tag v$version failed the check step"
if ! grep -qx "version=$version" "$work/out" || ! grep -qx "prerelease=false" "$work/out"; then
    fail "outputs: $(cat "$work/out")"
fi

# 3. Jobs that publish only run with a version from the check.
for job in publish bump-tap; do
    awk -v job="  $job:" '$0 == job { f = 1; next } f && /^  [a-z]/ { exit } f && /^    if: .*needs\.version\.outputs\.version != '\'''\''/ { ok = 1 } END { exit !ok }' "$wf" \
        || fail "job $job is not guarded by needs.version.outputs.version != ''"
done

# 4. The release kind comes from release-kind.sh, which refuses anything unclear.
# shellcheck disable=SC2016 # the literal text of the workflow step
grep -q 'sh core/packaging/release/release-kind.sh "$PRERELEASE"' "$wf" || fail "attach step does not use release-kind.sh"
kind="$root/core/packaging/release/release-kind.sh"
[ "$(sh "$kind" false)" = "--latest" ] || fail "false should give --latest"
[ "$(sh "$kind" true)" = "--prerelease" ] || fail "true should give --prerelease"
for bad in "" TRUE yes 0 "false "; do
    if sh "$kind" "$bad" >/dev/null 2>&1; then fail "release-kind accepted '$bad'"; fi
done
# 5. Phased roll-out (Task 14). One Pages writer at a time: release.yml's deploy
#    job and phase.yml share one concurrency group that never cancels a run.
pages_group() { # file -> "<group> <cancel-in-progress>" of the first job-level concurrency block
    awk '/^    concurrency:/ { c = 1; next } c && /^      group: / { g = $2 } c && /^      cancel-in-progress: / { x = $2 } c && /^    [a-z-]/ { c = 0 } /^  [a-z]/ { if (g != "") exit } END { print g, x }' "$1"
}
[ -f "$phase" ] || fail "phase.yml does not exist"
rg=$(pages_group "$wf")
pg=$(pages_group "$phase")
[ "$rg" = "pikko-pages false" ] || fail "release.yml deploy job concurrency is '$rg', wanted 'pikko-pages false'"
[ "$pg" = "$rg" ] || fail "phase.yml concurrency '$pg' differs from release.yml '$rg'"
# the concurrency block belongs to the job that deploys Pages
awk '/^  [a-z]/ { job = $1 } /^    concurrency:/ { cj = job } /uses: actions\/deploy-pages/ { dj = job } END { exit !(cj != "" && cj == dj) }' "$wf" || fail "release.yml: the concurrency group is not on the deploy job"
awk '/^  [a-z]/ { job = $1 } /^    concurrency:/ { cj = job } /uses: actions\/deploy-pages/ { dj = job } END { exit !(cj != "" && cj == dj) }' "$phase" || fail "phase.yml: the concurrency group is not on the deploy job"

# 6. Both workflows build the site with the shared script, verify it before
#    deploying, and the verify step comes first in the file.
for f in "$wf" "$phase"; do
    grep -q 'sh core/packaging/release/build-apt-site.sh ' "$f" || fail "$(basename "$f") does not use build-apt-site.sh"
    grep -q 'sh core/packaging/release/verify-apt-site.sh ' "$f" || fail "$(basename "$f") does not verify the site"
    if grep -q 'apt-ftparchive' "$f"; then fail "$(basename "$f") builds the repository inline instead of build-apt-site.sh"; fi
    v=$(grep -n 'verify-apt-site.sh ' "$f" | head -n 1 | cut -d: -f1)
    d=$(grep -n 'uses: actions/deploy-pages' "$f" | head -n 1 | cut -d: -f1)
    [ -n "$v" ] || fail "$(basename "$f"): no verify step"
    [ -n "$d" ] || fail "$(basename "$f"): no deploy step"
    [ "$v" -lt "$d" ] || fail "$(basename "$f"): the site is not verified before deploy-pages"
done
# shellcheck disable=SC2016 # the literal text of the workflow
grep -q 'PIKKO_APT_SIGNING_KEY: ${{ secrets.PIKKO_APT_SIGNING_KEY }}' "$phase" || fail "phase.yml does not pass the signing key to the build"
grep -q -- '--require-version' "$phase" || fail "phase.yml does not require the newest release in the pool"

# 7. phase.yml: daily 03:30 UTC plus manual runs, bash -eo pipefail, full
#    releases only, and it never builds code.
grep -q "^    - cron: '30 3 \* \* \*'" "$phase" || fail "phase.yml is not scheduled daily at 03:30 UTC"
grep -q '^  workflow_dispatch:' "$phase" || fail "phase.yml has no workflow_dispatch"
awk '/^defaults:/ { d = 1; next } d && /^  run:/ { r = 1; next } d && r && /^    shell: bash[ \t]*$/ { ok = 1 } /^[a-z]/ { d = 0; r = 0 } END { exit !ok }' "$phase" \
    || fail "phase.yml has no top-level defaults.run.shell: bash"
grep -q -- '--exclude-pre-releases' "$phase" || fail "phase.yml does not exclude pre-releases"
grep -q -- '--exclude-drafts' "$phase" || fail "phase.yml does not exclude drafts"
if grep -Eq 'cargo|docker|rustup|rust-toolchain|dpkg-buildpackage|make ' "$phase"; then fail "phase.yml builds code"; fi
if grep -q 'push:' "$phase"; then fail "phase.yml runs on push"; fi
# 8. The signed image (Task 18): publish-image needs build and publish, publish does not need
#    publish-image (an image failure never blocks apt fixes), the image comes from this run's
#    deb-amd64 artifact (never the Pages site), and the job is gated on vars.PIKKO_IMAGE_PUBLISH.
job_block() { # job name -> the job's lines
    awk -v job="  $1:" '$0 == job { f = 1; print; next } f && /^  [a-z]/ { exit } f { print }' "$wf"
}
needs_of() { # job name -> its needs list, one per line
    job_block "$1" | sed -n 's/^    needs: *//p' | head -n 1 | tr -d '[],' | tr ' ' '\n' | awk 'NF'
}
img=$(job_block publish-image)
[ -n "$img" ] || fail "release.yml has no publish-image job"
needs_of publish-image | grep -qx build || fail "publish-image does not need build"
needs_of publish-image | grep -qx publish || fail "publish-image does not need publish"
needs_of publish-image | grep -qx version || fail "publish-image does not need version"
if needs_of publish | grep -qx publish-image; then fail "publish needs publish-image: an image failure would block apt fixes"; fi
for other in bump-tap build test-linux; do
    if needs_of "$other" | grep -qx publish-image; then fail "$other needs publish-image"; fi
done
# shellcheck disable=SC2016 # literal workflow text
echo "$img" | grep -q "^    if: .*vars\.PIKKO_IMAGE_PUBLISH == 'true'" || fail "publish-image is not gated on vars.PIKKO_IMAGE_PUBLISH == 'true'"
echo "$img" | grep -q "needs.version.outputs.prerelease == 'false'" || fail "publish-image does not run for full releases only"
echo "$img" | grep -q 'name: deb-amd64' || fail "publish-image does not download the deb-amd64 artifact"
echo "$img" | grep -q -- '--local-debs' || fail "publish-image does not pass --local-debs"
echo "$img" | grep -q 'build-iso.sh' || fail "publish-image does not run build-iso.sh"
if echo "$img" | grep -v '^ *#' | grep -Eqi 'github\.io|pages|apt\.pikko|apt install|apt-get install[^|]* pikko'; then fail "publish-image fetches from the Pages site or the apt repository"; fi
echo "$img" | grep -q 'sign\.sh' || fail "publish-image does not sign"
echo "$img" | grep -q 'gh release upload' || fail "publish-image does not use gh release upload"
# shellcheck disable=SC2016 # literal workflow text
echo "$img" | grep -qF 'pikko-os-$VERSION-amd64.iso' || fail "publish-image does not attach the ISO"
echo "$img" | grep -q ' SHA256SUMS ' || fail "publish-image does not attach SHA256SUMS"
echo "$img" | grep -q 'SHA256SUMS\.minisig' || fail "publish-image does not attach SHA256SUMS.minisig"
echo "$img" | grep -q 'secrets\.PIKKO_IMAGE_SIGNING_KEY' || fail "publish-image does not read the signing key from the secret"
# the image workflow runs on pull requests touching os/image/** and uploads nothing
imgwf="$root/.github/workflows/image.yml"
[ -f "$imgwf" ] || fail "image.yml does not exist"
grep -q "^  pull_request:" "$imgwf" || fail "image.yml does not run on pull requests"
grep -q "'os/image/\*\*'" "$imgwf" || fail "image.yml is not limited to os/image/** changes"
grep -q 't_boot.sh' "$imgwf" || fail "image.yml does not run t_boot.sh"
if grep -Eq 'upload-artifact|gh release|sign\.sh|secrets\.' "$imgwf"; then fail "image.yml uploads or signs something"; fi
# 9. The testing channel (docs/design/2026-12-13-testing-channel.md): testing.yml is only called, by
#    ci.yml's testing-channel job, which waits for every test job and runs on integration-0.4.0
#    pushes only, once the founder turned PIKKO_TESTING_PUBLISH on. The signing key and the
#    deploy are in one job, in the same environment and Pages group as a release.
tw="$root/.github/workflows/testing.yml"
ci="$root/.github/workflows/ci.yml"
[ -f "$tw" ] || fail "testing.yml does not exist"
grep -q '^  workflow_call:' "$tw" || fail "testing.yml is not a called workflow"
if grep -Eq '^  (push|pull_request|pull_request_target|workflow_dispatch|schedule):' "$tw"; then fail "testing.yml can be started by something other than ci.yml"; fi
awk '/^defaults:/ { d = 1; next } d && /^  run:/ { r = 1; next } d && r && /^    shell: bash[ \t]*$/ { ok = 1 } /^[a-z]/ { d = 0; r = 0 } END { exit !ok }' "$tw" \
    || fail "testing.yml has no top-level defaults.run.shell: bash"
[ "$(grep -c 'secrets\.PIKKO_APT_SIGNING_KEY' "$tw")" = 1 ] || fail "testing.yml must read the apt signing key exactly once"
tp=$(awk '$0 == "  publish:" { f = 1; print; next } f && /^  [a-z]/ { exit } f { print }' "$tw")
echo "$tp" | grep -q 'secrets\.PIKKO_APT_SIGNING_KEY' || fail "the signing key is not in the publish job"
echo "$tp" | grep -q '^      name: github-pages$' || fail "testing publish is not in the github-pages environment"
echo "$tp" | grep -q '^      group: pikko-pages$' || fail "testing publish is not in the pikko-pages group"
echo "$tp" | grep -q 'cancel-in-progress: false' || fail "testing publish can be cancelled"
v=$(grep -n 'verify-apt-site.sh ' "$tw" | head -n 1 | cut -d: -f1)
d=$(grep -n 'uses: actions/deploy-pages' "$tw" | head -n 1 | cut -d: -f1)
if [ -z "$v" ] || [ -z "$d" ] || [ "$v" -ge "$d" ]; then fail "testing.yml does not verify the site before deploy-pages"; fi
grep -q 'sh core/packaging/release/build-apt-site.sh ' "$tw" || fail "testing.yml does not use build-apt-site.sh"
if grep -q 'apt-ftparchive' "$tw"; then fail "testing.yml builds the repository inline"; fi
cj=$(awk '$0 == "  testing-channel:" { f = 1; print; next } f && /^  [a-z]/ { exit } f { print }' "$ci")
[ -n "$cj" ] || fail "ci.yml has no testing-channel job"
echo "$cj" | grep -q "github.ref == 'refs/heads/integration-0.4.0'" || fail "testing-channel is not limited to integration-0.4.0"
echo "$cj" | grep -q "github.event_name == 'push'" || fail "testing-channel can run on a pull request"
echo "$cj" | grep -q "vars.PIKKO_TESTING_PUBLISH == 'true'" || fail "testing-channel is not gated on vars.PIKKO_TESTING_PUBLISH"
echo "$cj" | grep -q "uses: ./.github/workflows/testing.yml" || fail "testing-channel does not call testing.yml"
# every other job of ci.yml that runs on a push must be waited for
awk '/^jobs:/ { j = 1; next } j && /^  [a-z][a-z0-9-]*:[ \t]*$/ { sub(/:.*/, ""); gsub(/ /, ""); print }' "$ci" > "$work/ci-jobs"
while read -r job; do
    # the phone jobs (mobile, mobile-*) are skipped unless mobile/ or the link changes, and publish nothing
    case "$job" in testing-channel | no-attribution | labwc-upstream | mobile | mobile-*) continue ;; esac
    echo "$cj" | grep -q "^      - $job$" || fail "testing-channel does not wait for the $job job"
done < "$work/ci-jobs"
# the other site builders keep the testing suite, or their deploy would remove it
for f in "$wf" "$phase"; do
    grep -q 'testing-fetch.sh testing-debs' "$f" || fail "$(basename "$f") does not fetch the test builds"
    # shellcheck disable=SC2016 # literal workflow text
    grep -q 'build-apt-site.sh site site/pool "$RUNNER_TEMP/phase-table" testing-debs' "$f" || fail "$(basename "$f") does not build the testing suite"
done
echo "WORKFLOW TEST OK"
