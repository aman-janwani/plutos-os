# Build cache for the package and ISO builds

`os/docker/release-package.Dockerfile` compiles every Rust crate in release mode.
That used to start from nothing on each run (about 17 of 33 minutes of an ISO build).
Now the compiler output is kept between runs.

## How it works

- **sccache** wraps `rustc` inside the docker build (`os/docker/sccache-env.sh`) and
  stores each compiled unit in the GitHub Actions cache. A one-crate change rebuilds
  that crate and what links it; every dependency is a cache hit. The key of a unit
  covers its source, flags, compiler version, target and the exact version of each
  dependency, so a changed `Cargo.lock` or toolchain cannot reuse a stale unit. The
  cache namespace also carries the Rust version and architecture.
- The same cache serves `cargo install cargo-deb`.
- Downloaded crates are fetched on the runner by `.github/actions/build-cache`, kept
  with `actions/cache` (key: hash of the four `Cargo.lock` files), and passed in as a
  named build context.
- The build entry point is `os/docker/build-release-pkg.sh` (same arguments as
  `docker build`, minus `-f` and the context). `release.yml` and `remote-test.yml` use it.
- **A miss or a broken cache is a full build.** If the cache does not answer at
  start-up, sccache is left off; if it fails mid-build, sccache compiles normally.

## Security

- Only a push or a dispatch on `pikkoos/pikko-os` itself writes the cache. A pull
  request run gets no credentials, so it builds uncached.
- The three `ACTIONS_*` values reach docker only as BuildKit secrets (files under
  `/run/secrets`, never build args or layers) and are deleted from the runner after.
  Check with `docker history --no-trunc pikko-pkg`.
- Size: the cache is bounded by GitHub's 10 GB per repository limit; old entries
  expire after 7 days unused.

## Clearing it

- Everything: `gh cache list --repo pikkoos/pikko-os`, then `gh cache delete --all`.
- Only the compiler output: raise `PIKKO_CACHE_EPOCH` in `os/docker/sccache-env.sh`
  (the default `1`); the old entries age out.

## One copy only

sccache writes thousands of small entries (`sccache/...`), so there is no single key to
overwrite. Instead, after a successful trusted `remote-test` build,
`.github/actions/build-cache-prune` deletes every `sccache/` entry that was last used
before that build started, through the cache API with the job token (`actions: write`,
used only by that step). What remains is what the latest build read or wrote: one set
(about 5 GB), whatever the commit history. Only `sccache/` keys are touched; the crate
download cache (`cargo-seed-`) is left alone. Two builds at once are safe: entries the
other build used are newer than this build's start. `release.yml` does not prune, so
tag builds only add entries; the next `remote-test` prune clears the stale ones (and any
arm64 entries it did not use, which the next arm64 build rebuilds).
