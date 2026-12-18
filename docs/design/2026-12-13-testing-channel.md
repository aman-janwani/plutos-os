# The testing update channel

Status: approved by the founder · 13 December 2026 ("Test channel")

## Intent

People who help test Plutos OS should get each build of the next release within hours of it passing CI, without waiting for a tag and without anyone else seeing it. Everyone else stays on `stable`, which only `v*` tag releases feed.

## What a test build is

On every push to `integration-0.4.0`, after every CI job has passed, `.github/workflows/testing.yml` builds all the packages (the same Dockerfile and package tests as a release) at the version `<workspace version>~test<UTC yyyymmddHHMM>`, for example `0.4.0~test202612131200`.

dpkg sorts `~` before everything, so:

- `0.4.0~test202612131200` is older than `0.4.0`: when the release comes it replaces the last test build, and a tester ends up on the real release with no step of their own.
- a later stamp is newer than an earlier one, so every build is an upgrade of the one before.
- it is newer than any earlier release (`0.3.x`), so a tester gets it.

`core/packaging/release/testing-version.sh` makes the version and the tag and accepts only a plain `X.Y.Z` workspace version. `testing-channel-test.sh` checks the ordering with `dpkg --compare-versions`.

## Where the builds go

The apt site (`https://plutos-operating-system.github.io/plutos-os`, signed with the same key as `stable`) gets a second suite:

- `dists/testing` with `Origin: Pikko`, `Codename: testing`, `Suite: testing`, signed like `stable` (`InRelease`, `Release.gpg`, same public keyring).
- its packages sit in `pool-testing/`, never in `pool/`, with `Phased-Update-Percentage: 100` (a test build is not phased in).
- `stable` is built from the same inputs as before and is byte-identical with or without `testing` (the test checks this).

GitHub Pages deploys the whole site at once, so every workflow that deploys it must rebuild `testing` too, or its deploy would remove it. `release.yml`, `phase.yml` and `testing.yml` all call `build-apt-site.sh` with the testing debs. The debs live between deploys as GitHub pre-releases tagged `testing-<stamp>` (a pre-release is never "Latest", and `phase.yml` and `release.yml` already ignore pre-releases when they look for releases). `testing-fetch.sh` lists only tags that are exactly `testing-` and twelve digits and takes the newest five whose amd64 and arm64 debs are both attached; after a successful deploy `testing-fetch.sh --prune` deletes the older ones. Five builds is a few days of rollback.

## Who may publish

`testing.yml` can only be called, by the `testing-channel` job at the end of `ci.yml`:

- it `needs` every other CI job and runs only in a full run (a `push` to a `release/**` or `integration-*` branch), never on a pull request, so no pull request run can reach the signing key;
- it publishes only from the branches the `github-pages` environment allows, listed once in its condition in `ci.yml`: `integration-0.4.0` and every `release/*` branch, so a release branch whose full run is green republishes the testing suite. Other integration branches run every test but publish nothing. The release gate (`tools/ci-full-run.py green`) judges the test jobs only, never testing-channel or full-report, so a branch that cannot publish still counts as green;
- github-pages deployment policy (set by the founder, 2026-12-18; `workflow-test.sh` checks that testing-channel's list stays within it): branches `integration-0.4.0`, `main`, `release/*`; tags `v*`. Change this line together with the environment, then the list in `ci.yml`;
- it publishes only from a full run (every push to an `integration-*` or `release/**` branch runs every job; pull requests and main run the unit jobs only), never from a run of the unit jobs alone;
- it is off until the repository variable `PIKKO_TESTING_PUBLISH` is `true` (the same pattern as `PIKKO_IMAGE_PUBLISH`);
- the signing secret `PIKKO_APT_SIGNING_KEY` is read once, in the job that deploys, which runs in the `github-pages` environment and the `pikko-pages` concurrency group, as a release does;
- the site is verified (`verify-apt-site.sh`, both suites) before anything is deployed;
- `workflow-test.sh` checks all of this.

## On the computer

`sudo pikko updates channel testing` writes two files and `sudo pikko updates channel stable` removes them:

- `/etc/apt/sources.list.d/pikko-testing.sources`: the stable source's address and key (copied from `pikko.sources`, so the two never disagree) with `Suites: testing`. A file of its own, never shipped by a package, so a package upgrade never fights the person's choice. The stable source stays: with both suites, apt takes the newest version, which is a test build until a release overtakes it.
- `/etc/apt/apt.conf.d/54pikko-testing-channel`: the unattended-upgrades pattern `origin=Pikko,codename=testing`, next to `52pikko-auto-updates`'s `codename=stable`. `pikko updates off` sets it aside (`.disabled`) with the stable one and `on` puts it back.

`pikko updates channel` shows the channel and `pikko updates status` has a `Channel:` line. Going back to stable does not downgrade: a test build stays until the next release, which is newer.

`sudo pikko updates now` refreshes the package lists and installs what is waiting, then says what changed (`Pikko updated from A to B.`, `Pikko is up to date (B).`, or what failed). On an install the installer put on full snapshots, where `apt-daily-upgrade` is masked and `pikko-snapup` prepares every update in a snapshot, it runs `pikko-snapup prepare` instead, so a test build gets the same snapshot and fallback; it says to restart. Elsewhere it runs `unattended-upgrade`, or `apt-get install --only-upgrade` on the installed Pikko packages when unattended-upgrades is missing.

## In the installer

The choices page has a checkbox "Get test builds (for testing Plutos)", off by default and not offered when the person only tries. Ticked, the answer `testing` reaches `pikko-install`, whose Configure stage writes the same two files into the new system. Nothing is written otherwise.

## In Settings

Updates & recovery shows, above the updater's own rows and whenever the computer was installed from the Plutos update source (`pikko` and `pikko.sources` are there): "Which updates this computer gets" with Stable and Test builds, the installed version, and an "Update now" button with a line for progress and the result. Both run the same commands as the terminal, `pkexec /usr/bin/pikko updates channel stable|testing` and `pkexec /usr/bin/pikko updates now`, so the person's password is asked for by the session's polkit prompt (action `org.pikkoos.updates`, `auth_admin_keep`, shipped by `pikko-system`) and Settings writes no system file. The page sends one of two channel words; the program and its arguments are fixed in `desktop/apps/settings/src/backend/update_channel.rs`. A dismissed prompt changes nothing and says so.

## Not in this change

- Settings reading the snapshot updater's own state (the page's mode, window and history rows); that follows the updater port and is a change of its own.
- Publishing the first build: the public keyring is committed (`core/packaging/release/pikko-archive-keyring.gpg`, the one the site publishes); the founder sets `PIKKO_TESTING_PUBLISH`, and checks that the `github-pages` environment accepts deployments from `integration-0.4.0`.
