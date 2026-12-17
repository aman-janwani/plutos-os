# Plutos for Mac Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Mac app that opens with a hotkey and does three jobs from start to finish: find a file, tidy a folder, write a document. Every change is shown first or asked for, and can be undone, after a restart too.

**Architecture:**
- `core/pikko-ipc` gets one new request, `App`, and one new response, `App`. They carry everything the Mac app needs and reach nothing else.
- `core/pikko-agent` gets an `app` module: the allowed folders, file name search, request ids with Stop and steps, tidying, writing and questions. Tidying and writing go through the existing executor and change journal.
- `mac/` is a new Rust workspace with one crate, `mac/app`. It owns the panel, hotkey, menu bar icon, notifications and updates, runs its own `agentd` as a child process, and passes messages. It decides nothing about what is allowed.
- `desktop/ui/src/surfaces/macbar` is the pages. They know files by tokens, never by path.

**Tech Stack:** Rust 1.93 (edition 2024), tokio, `tao` 0.38, `wry` 0.58, `global-hotkey` 0.11, `tray-icon` 0.28, `objc2` 0.6 with the `objc2-*` 0.3 framework crates, TypeScript and Preact, Playwright (WebKit), GitHub's `macos-15` and `macos-15-intel` machines.

**Spec:** `docs/superpowers/specs/2026-12-17-plutos-for-mac-design.md` is the authority. Drawings: `docs/superpowers/specs/2026-12-17-plutos-for-mac/screens.png`, called "drawing 1" to "drawing 8" here.

## Global Constraints

- **agentd stays the only place that plans, asks, acts, records and undoes.** The app and the pages never touch the person's files, except to open one or show it in Finder.
- **The messages only grow.** No existing request, response or field changes shape. An older `pikko` must work with the new agentd, and a new `pikko` with an older agentd. Find out what agentd can do from `StatusInfo.features`, never from the protocol number.
- **No attribution.** No assistant vendor names in tracked files or commit messages, except where the product already names a model provider. No `Co-Authored-By` or similar lines. `core/docker/no-attribution.sh "origin/main..HEAD"` must pass. Never `--no-verify`.
- **Tests run on GitHub** through `tools/remote-test.sh`. Its logs are public: no secrets, no real file names. It needs the branch pushed; the coordinator does that.
- **On this Mac, only small Rust tests**, one crate at a time, always with `CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`, and delete the `target/` folder afterwards. The disk is nearly full.
- **Nothing before milestone 4 needs a certificate or a secret.** Steps that do are marked **BLOCKED ON FOUNDER**.
- **Nothing is published** (release, website, Homebrew tap) without the founder's yes.
- **Secrets:** a cloud key is never logged, never in an event, never sent back to a page. Certificate files and passwords are put into GitHub by the founder himself.
- **macOS 14 or newer**, Apple chips and Intel: `MACOSX_DEPLOYMENT_TARGET=14.0`, `LSMinimumSystemVersion` 14.0.
- **Words people see** are plain, short, sentence case, and for everyone. Examples are everyday ones: a street party, a rental contract, holiday photos. Text in this plan in “quotes” under a *Copy* heading is fixed; use it exactly.
- New dependencies must be compatible with Apache-2.0 and appear in `core/packaging/THIRD-PARTY-NOTICES.txt` (`tools/third-party-notices.sh`).

### Short forms used in the steps

- `CORE <args>` = `cd core && CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo test <args>`
- `MAC <args>` = `cd mac && CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 cargo test <args>`
- `UI <spec>` = `tools/remote-test.sh --label macbar -- "chmod -R a+rwX desktop/ui && desktop/docker/ui-run.sh npm ci && desktop/docker/ui-run.sh npm run lint && desktop/docker/ui-run.sh npm run typecheck && desktop/docker/ui-run.sh npx playwright test <spec>"`
- "Commit" = commit the files the task lists, with a plain message that says what changed.

## Review Focus

These follow from the spec, and no line of it asks for them. Each has a test in the task named.

1. **The answer's place changes between the label and Return.** Ollama quits, or someone turns "This Mac only" on from the terminal. A request labelled "on this Mac" must never go to the cloud. (Tasks 15 and 16: the request carries the place that was shown, and agentd refuses if it would differ.)
2. **A macOS dialog takes the keyboard mid-request.** A folder permission or Keychain prompt makes the bar lose focus, which closes it. The typed words and the running job must survive. (Tasks 6 and 8.)
3. **A list that is no longer true.** The Mac slept for an hour with the list open, agentd restarted, or the file list changed. The yes must not act on an old list. (Tasks 11 and 13.)
4. **A file that is still being saved** but has an ordinary name, such as a browser or a camera import writing `holiday.mp4`. Moving it can break the save. (Task 11: anything changed in the last 10 seconds stays.)
5. **Two things at once.** Return pressed twice, Undo pressed twice, a second tidy while one runs, Stop arriving just after the work finished. (Tasks 9, 12 and 14.)

## Choices made here

| Need | Choice | Why |
|---|---|---|
| App loop, ordinary windows | `tao` 0.38.0 (Apache-2.0) | Has the Accessory policy (no Dock icon) and `Event::Reopen`. Moves to Windows. |
| Web view | `wry` 0.58.2 (Apache-2.0 or MIT) | Own address scheme and message handler. **Always `with_focused(false)`:** otherwise its macOS code calls `NSApplication.activate`, which would take the keyboard from the app behind. |
| Hotkey | `global-hotkey` 0.11.0 (Apache-2.0 or MIT) | Uses `RegisterEventHotKey`, so it needs no Accessibility permission. Must be made on the main thread. |
| Menu bar icon and menu | `tray-icon` 0.28.0, which re-exports `muda` 0.22 (MIT or Apache-2.0) | Template icon for light and dark menu bars. |
| The floating panel | our own `NSPanel` subclass with `objc2` 0.6.5 (MIT) and `objc2-app-kit` 0.3.2 (Zlib, Apache-2.0 or MIT) | `tao` windows can't be non-activating panels. `wry` can attach to any `NSView` through `raw-window-handle` 0.6. |
| Notifications | `objc2-user-notifications` 0.3.2 | Needs a real app bundle, so it is off when run outside one. |
| Start at login | `objc2-service-management` 0.3.2 (`SMAppService.mainAppService`) | The macOS 13+ way; shows in System Settings under Login Items. |
| Never replacing a file | `libc`: `renamex_np` with `RENAME_EXCL` on macOS, `renameat2` with `RENAME_NOREPLACE` on Linux | The check and the move are one step. |
| Same letters, different bytes | `unicode-normalization` 0.1.26 (MIT or Apache-2.0, and Unicode-3.0) | macOS may hand back split accents; Tamil and emoji names must match. |

Check each version again on crates.io when its task starts and pin with `~`. One download for both chips: two builds joined with `lipo`.

**Milestones.** Each ends with something that runs.

| | Tasks | Ends with |
|---|---|---|
| 1. The bar and finding | 1–8 | The founder can try it on this Mac |
| 2. Tidying with Undo | 9–13 | A practice folder is tidied, stopped and put back |
| 3. Writing and questions | 14–17 | “Write one page about our street party” opens as a Word document |
| 4. A real app | 18–23 | A signed `.dmg` (needs the founder's certificate) |

**Order.** Task 1 goes to `main` first, as its own small pull request: `remote-test` always runs the workflow file from `main`. Then Task 2. Then Tasks 3–4 (Rust) and Task 6 (pages) can run side by side. From Task 9 on, run in order; within milestone 3, Tasks 14 and 15 can swap.

**Neighbours.** `pap-stage3` also changes `core/agentd/src/main.rs` (the helper launch), `core/pikko-agent/src/undo.rs` and `executor.rs` (the `AppToken` parts), `.github/workflows/ci.yml` (`desktop-logic`), both `Cargo.lock` files and the notices. `release-0.4.1` changes `core/Cargo.toml`, the lock files, `ci.yml` and Office files. Merge `main` before Tasks 9, 12 and 20, regenerate lock files and notices instead of merging them by hand, and don't edit `desktop/ui/src/lib/bridge.ts`, `lib/pap/*`, `desktop/web-host` or Office files.

## File structure

```
core/pikko-ipc/src/app.rs            messages of the Mac app (new)
core/pikko-agent/src/app/mod.rs      AppPart: answers Request::App (new)
core/pikko-agent/src/app/folders.rs  the allowed folders and where they are (new)
core/pikko-agent/src/app/search.rs   the name index (new)
core/pikko-agent/src/app/runs.rs     request ids, Stop, steps (new)
core/pikko-agent/src/app/kinds.rs    which file type goes in which folder (new)
core/pikko-agent/src/app/problem.rs  why something couldn't be done, in words (new)
core/pikko-agent/src/tools/files_tidy.rs   tool "files.tidy" (new)
core/pikko-agent/src/tools/docs_write.rs   tool "docs.write" (new)
core/pikko-agent/src/{journal,undo,executor,tool,service,router,tier,secrets,model}.rs, generate/mod.rs
core/agentd/src/main.rs              wiring
mac/Cargo.toml, mac/app/             the app (new workspace)
mac/app/src/lib.rs                   everything testable without a screen
  paths.rs client.rs supervisor.rs peer.rs tokens.rs calls.rs host.rs settings.rs updates.rs report.rs
mac/app/src/native/                  panel.rs webview.rs tray.rs hotkey.rs notify.rs login.rs window.rs
mac/app/src/{main.rs,smoke.rs}
mac/{dev.sh,bundle.sh,sign.sh,dmg.sh,ci-test.sh}, mac/app/Info.plist.in
desktop/ui/src/surfaces/macbar/      index.tsx host.ts state.ts Bar.tsx Files.tsx List.tsx Work.tsx
                                     Problem.tsx Key.tsx History.tsx Settings.tsx Welcome.tsx macbar.css
desktop/ui/src/gen/mac/              TypeScript made from mac/app/src/calls.rs
desktop/ui/src/lib/mock-machost.ts, desktop/ui/tests/macbar*.spec.ts
```

---

# Milestone 1: the bar and finding files

### Task 1: Let GitHub test Mac work

**Files:**
- Modify: `.github/workflows/remote-test.yml` (steps “Free disk space”, “Allow unprivileged user namespaces”, “Enable KVM”)
- Modify: `core/docker/no-attribution.sh:49`, `core/docker/no-attribution-test.sh:60`

**Interfaces:** Produces: `tools/remote-test.sh --runner macos-15 -- CMD` works; `mac/` is scanned.

- [ ] **Step 1: Failing test.** In `no-attribution-test.sh` change the loop to `for d in core desktop os mac .github`. Run `sh core/docker/no-attribution-test.sh`. Expected: it fails for `mac`.
- [ ] **Step 2:** Add `mac` to the `git ls-files --` list in `no-attribution.sh`. Run the test again. Expected: pass.
- [ ] **Step 3:** Change the `if:` of the three Linux steps to `runner.environment == 'github-hosted' && runner.os == 'Linux'`. “Enable KVM” has no `|| true` on its first line, so today a Mac run stops there.
- [ ] **Step 4:** Commit, and open the pull request to `main` (coordinator). After it merges: `tools/remote-test.sh --runner macos-15 --label mac-hello -- "sw_vers && rustc --version"`. Expected: success, and the log names macOS 15.

### Task 2: The messages

**Files:**
- Create: `core/pikko-ipc/src/app.rs`
- Modify: `core/pikko-ipc/src/lib.rs` (`PROTOCOL_VERSION` 5 → 6, the two variants), `core/pikko-cli/src/main.rs` (`show()`), `core/pikko-agent/src/service.rs` (`handle`), `core/pikko-agent/tests/lock.rs` (`allowed_while_locked`, `every_request`)
- Test: `core/pikko-ipc/tests/compat.rs`, `core/pikko-link/tests/allow.rs`

**Interfaces:** Produces, for every later task:

```rust
// Request::App(AppRequest)  -> {"type":"app","op":"search",...}
// Response::App(AppReply)   -> {"type":"app","data":{"reply":"found",...}}
#[serde(tag = "op", rename_all = "snake_case")]
pub enum AppRequest {
    State,
    SetFolders { folders: Vec<Folder> },
    Search { seq: u64, query: String },
    Ask { id: Uuid, #[serde(flatten)] job: AppJob },
    Approve { id: Uuid, approval: Uuid },
    Cancel { id: Uuid },
    List { approval: Uuid },
    RemoveData,
}
#[serde(rename_all = "snake_case")]
pub enum Folder { Downloads, Documents, Desktop }
#[serde(tag = "job", rename_all = "snake_case")]
pub enum AppJob {
    Tidy { folder: Folder },
    Write { text: String, place: Where },
    Question { text: String, place: Where },
}
#[serde(tag = "reply", rename_all = "snake_case")]
pub enum AppReply {
    State(AppState),
    Found { seq: u64, files: Vec<FileHit>, ready: bool, refused: Vec<Folder>, ask: Option<AskRow> },
    Step { id: Uuid, steps: Vec<String>, now: u32, place: Where },
    Asking { id: Uuid, approval: Uuid, summary: String, button: String, groups: Vec<ListGroup>, note: String },
    List { approval: Uuid, files: Vec<ListFile> },
    Answer { id: Uuid, text: String, place: Where },
    Done { id: Uuid, message: String, detail: String, change_id: Option<Uuid>, files: Vec<String>, place: Where },
    Stopped { id: Uuid, message: String, change_id: Option<Uuid> },
    Problem { id: Option<Uuid>, problem: AppProblem, message: String, folder: Option<Folder> },
    Ok,
}
pub struct AppState {
    pub folders: Option<Vec<Folder>>,          // None: never chosen
    pub question: Option<Where>, pub write: Option<Where>,
    pub write_problem: Option<AppProblem>,
    pub device_only: bool, pub cloud_key: bool, pub cap_usd_per_month: f64,
    pub running: Option<Uuid>,
}
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AskRow { Tidy { folder: Folder }, Write { place: Option<Where> }, Question { place: Option<Where> } }
pub struct ListGroup { pub folder: String, pub words: String, pub count: u32 }  // "Downloads/PDFs", "23 PDFs", 23
pub struct ListFile { pub name: String, pub group: u32 }
#[serde(rename_all = "snake_case")]
pub enum AppProblem {
    NoKey, KeyRefused, MonthlyLimit, Offline, ThisMacOnly, Keychain, OutOfCredit, CloudBusy, BadAnswer,
    NoLocalModel, PlaceChanged, FolderRefused, DiskFull, Busy, ListExpired, SaveFailed, NotHere,
    #[serde(other)] Other,
}
```

`Step.now` is the index of the step being worked on; those before it are done. Paths in `files` go only to the app, which swaps them for tokens. `SetFolders`, `RemoveData` and a `Cancel` that found its run answer `Ok`; a `Cancel` that found none answers `Problem{NotHere}`; `Approve` or `List` for a question that isn't waiting answers `Problem{ListExpired}`. (These shapes were tried with serde and read back the same, unknown problems included.)

- [ ] **Step 1: Failing tests** in `compat.rs`:
  - `protocol_version_is_the_one_this_branch_set`: expects 6.
  - `protocol_is_6_and_old_lines_are_byte_identical`: every line the protocol 5 test already pins is unchanged.
  - `app_request_round_trips`: each `AppRequest`; `Search{seq:7,query:"rental"}` is exactly `{"type":"app","op":"search","seq":7,"query":"rental"}`, and `Ask` with `Tidy{Downloads}` has `"op":"ask","job":"tidy","folder":"downloads"`.
  - `app_reply_round_trips`: each `AppReply`.
  - `an_older_agentd_rejects_app_as_unknown`, the same pattern as the existing old-agentd tests: the 0.4.0 request list fails to parse it, which makes an old agentd answer “I didn't understand that request.”
  - `an_unknown_problem_becomes_other`: `"problem":"new_thing"` parses as `Other`.
  - In `allow.rs`: `a_phone_cannot_send_app` expects `NOT_FOR_PHONES`.
- [ ] **Step 2:** `CORE -p pikko-ipc`. Expected: does not compile.
- [ ] **Step 3: Implement.** Types as above. `Service::handle` answers `App` with `Response::Error{"I can't do that on this computer."}` until Task 3. `App` is refused while locked. `pikko`'s `show()` prints “This answer is for the Plutos app.”
- [ ] **Step 4:** `CORE -p pikko-ipc -p pikko-link -p pikko-cli` and `CORE -p pikko-agent --test lock`. Expected: pass. Also `cargo check --manifest-path desktop/Cargo.toml -p pikko-shell-core -p pikko-bridge`: the desktop crates still build.
- [ ] **Step 5:** Commit.

### Task 3: agentd knows the app: folders, state and safe practice copies

**Files:**
- Create: `core/pikko-agent/src/app/mod.rs`, `app/folders.rs`
- Modify: `core/pikko-agent/src/service.rs` (`pub app: Option<Arc<AppPart>>`, `features()` adds `app`), `core/pikko-agent/src/secrets.rs`, `core/agentd/src/main.rs`
- Test: `core/pikko-agent/tests/app_state.rs`, `core/agentd/tests/app_socket.rs`

**Interfaces:**
- Produces: `AppPart::new(home: PathBuf, config: PathBuf) -> AppPart`; `AppPart::allowed(&self) -> Vec<(Folder, PathBuf)>`; `Folder::{name() -> "Downloads"|"Documents"|"Desktop"}`; `Service::with_app(self, AppPart) -> Self`; `SecretStore::has(&self, name: &str) -> bool` (default: `get().is_some()`).
- Produces: agentd flag `--with-app`, and for **debug builds only** the variables `PIKKO_FILES_HOME` and `PIKKO_KEYCHAIN_SERVICE`.

- [ ] **Step 1: Failing tests**
  - `folders_start_unchosen_and_survive_a_restart`: `State.folders == None`; after `SetFolders{[Downloads]}` a new `AppPart` on the same config gives `Some([Downloads])`. The file is `<config>/app.json`.
  - `a_damaged_folder_file_means_no_folders`: broken JSON gives `Some([])`, never all three.
  - `state_never_reads_the_key`: a store that counts `get` calls has 0 after `State`, and `cloud_key` is true through `has`.
  - `app_is_listed_in_features_only_when_on`. `app_tidy`, `app_write` and `app_question` join it in Tasks 11, 14 and 15; the page shows a job only when its feature is there.
  - In `app_socket.rs` (real agentd, `--fake-system`): `app_state_over_the_socket`; `with_app_exits_when_stdin_closes`: started with `--with-app` and a piped stdin, it exits within 2 s of the pipe closing; `without_the_flag_a_closed_stdin_changes_nothing`.
  - `release_builds_ignore_the_practice_variables`: the function that reads them returns `None` when `debug_assertions` is off (test the function with the flag passed in).
- [ ] **Step 2:** `CORE -p pikko-agent --test app_state`. Expected: fails.
- [ ] **Step 3: Implement.**
  - On macOS, `has` searches the Keychain for attributes only (`security_framework::item::ItemSearchOptions`, no data), which never makes macOS ask.
  - agentd turns the app part on for macOS, and everywhere with `--fake-system`.
  - `--with-app` waits for end of file on stdin, then stops all runs (from Task 9 on), lets the current file finish and exits 0. So a crashed app never leaves an agentd behind.
  - `PIKKO_FILES_HOME` moves only the three folders and the place documents are saved. `HOME` stays, because the Keychain needs it.
- [ ] **Step 4:** `CORE -p pikko-agent --test app_state`, `CORE -p agentd --test app_socket`. Expected: pass. **Step 5:** Commit.

### Task 4: Finding files by name

**Files:**
- Create: `core/pikko-agent/src/app/search.rs`; Test: `core/pikko-agent/tests/app_search.rs`
- Modify: `core/pikko-agent/src/app/mod.rs`, `core/pikko-agent/Cargo.toml` (`unicode-normalization = "~0.1"`)

**Interfaces:** Produces: `NameIndex::refresh(&self, folders: Vec<(Folder, PathBuf)>)`, `NameIndex::find(&self, query: &str, limit: usize) -> Found`, `struct Found { files: Vec<FileHit>, ready: bool, refused: Vec<Folder> }`.

Rules: the query and names are compared in NFC and lower case. Names split into words at spaces and `. _ - ( ) [ ] ,`; never at Tamil vowel signs. Every query word must start a word of the name, or failing that be somewhere in it. Order: all words start a word, then the newest changed. Eight results. Limits: 200,000 names, 12 levels deep.

- [ ] **Step 1: Failing tests**
  - `two_words_match_across_dashes`: “rental contract” finds `Rental contract 2026.docx` and `rental-contract-signed.pdf`.
  - `only_allowed_folders`: a match in `~/Pictures`, or in Documents when only Downloads is allowed, isn't found.
  - `hidden_files_and_package_insides_are_skipped`: `.rental.pdf` and `Trip.app/Contents/rental.txt` aren't found; `Trip.app` itself is.
  - `links_are_not_followed`: a link to `/` inside Downloads ends quickly and adds nothing.
  - `accents_tamil_and_emoji_match`: `résumé.pdf` written with split accents is found by the joined form; `வாடகை ஒப்பந்தம்.pdf` by “ஒப்பந்தம்”; `🎉 street party.docx` by “🎉”.
  - `a_refused_folder_is_named`: a folder with mode 000 is in `refused`, and the others still give results.
  - `a_file_gone_since_the_index_is_not_shown`.
  - `a_big_folder_answers_fast`: 100,000 names, `find` in under 30 ms in a release build (`#[ignore]`, run remotely).
  - `file_names_never_reach_subscribers`: a subscriber sees no event after a search.
- [ ] **Step 2:** `CORE -p pikko-agent --test app_search`. Expected: fails.
- [ ] **Step 3: Implement.** `State` starts a refresh if the index is older than 5 s; it runs in `spawn_blocking`, so typing never waits for the disk. Until the first one is done, `ready` is false. `Search` uses the last index and drops files that are gone. `Found.ask` stays `None` until Task 16.
- [ ] **Step 4:** Run the tests, then `tools/remote-test.sh --runner macos-15 --label app-search -- "cd core && cargo test --release -p pikko-agent --test app_search -- --include-ignored"`. Expected: pass. **Step 5:** Commit.

### Task 5: The app's own agentd

**Files:**
- Create: `mac/Cargo.toml`, `mac/Cargo.lock`, `mac/app/Cargo.toml`, `mac/app/src/lib.rs`, `paths.rs`, `client.rs`, `supervisor.rs`, `peer.rs`; Test: `mac/app/tests/supervisor.rs`, `tests/client.rs`

**Interfaces:**
- Consumes: `pikko-ipc` (path dependency), `agentd --with-app` (Task 3).
- Produces:
  - `Paths::real() -> Paths`, `Paths::dev(dir: &Path) -> Paths` with `socket, config, data, files_home: Option<PathBuf>, log, bundle_bin, keychain_service: Option<String>`.
  - `AgentClient::request(&self, Request) -> Result<Response, ClientError>`; `AgentClient::run(&self, AppRequest, on: impl FnMut(AppReply)) -> Result<(), ClientError>` (its own connection, read until a final reply).
  - `peer_program(stream: &UnixStream) -> Option<PathBuf>` (`LOCAL_PEERPID`, then `proc_pidpath`).
  - `enum Trouble { Homebrew { brew: PathBuf }, AnotherCopy, WontStart }`; `Supervisor::start(Paths) -> watch::Receiver<AgentHealth>` with `enum AgentHealth { Starting, Ready, Trouble(Trouble) }`; `Supervisor::{try_again, stop_homebrew, shutdown}`.

Who already answers on the socket decides what happens:

| Who answers | What the app does |
|---|---|
| Nobody | Starts its own `Contents/MacOS/agentd --with-app` |
| A program in a Homebrew folder (`/Cellar/pikko/`) | `Trouble::Homebrew`. Starts nothing until it is gone. “Stop it” runs `brew services stop pikko` |
| Its own agentd, left over | Ends that process, waits for it, starts a new one |
| Anything else | `Trouble::AnotherCopy` |

- [ ] **Step 1: Failing tests** (with a small fake agentd script and the real `agentd --fake-system`)
  - `starts_agentd_and_becomes_ready`; `three_failed_starts_are_trouble`: a program that exits at once is tried 3 times (waits 0.2 s, 1 s, 3 s), then `WontStart`; `try_again_starts_over`.
  - `a_restart_exit_is_not_a_failure`: agentd's own restart exit code starts it again and doesn't count.
  - `a_homebrew_agentd_is_left_alone`: the deciding function, given `/opt/homebrew/Cellar/pikko/0.4.0/bin/agentd`, says `Homebrew`, and no child is started.
  - `shutdown_closes_the_pipe_and_waits_for_the_current_file`.
  - `run_delivers_replies_in_order_and_ends_on_the_last`; `an_older_agentd_is_reported_not_a_hang`: the “didn't understand” answer becomes `ClientError::TooOld`.
  - `the_log_keeps_no_more_than_1_mb`: agentd's output goes to `~/Library/Logs/Plutos/agentd.log`.
- [ ] **Step 2:** `MAC -p plutos-mac`. Expected: fails. **Step 3:** Implement. The socket runs on a tokio thread; the main thread is kept for macOS.
- [ ] **Step 4:** Run again. Expected: pass. Then `rm -rf mac/target core/target`. **Step 5:** Commit.

### Task 6: The bar's page

**Files:**
- Create: `desktop/ui/src/surfaces/macbar/{index.tsx,host.ts,state.ts,Bar.tsx,Files.tsx,Problem.tsx,macbar.css}`, `desktop/ui/src/lib/mock-machost.ts`, `desktop/ui/tests/macbar.spec.ts`, `mac/app/src/calls.rs`, `mac/app/tests/bindings.rs`, `desktop/ui/src/gen/mac/*.ts` (generated)
- Modify: `desktop/ui/build.mjs` (`TITLES.macbar = "Plutos"`), `desktop/ui/tests/harness.ts` (`mountMac`), `desktop/shell/build.rs:84` (leave out `dist/macbar`; the greeter and lock screen already keep only their own page)

**Interfaces:** Produces, generated with `ts-rs` like `desktop/bridge`:

```rust
#[serde(tag = "call", rename_all = "snake_case")]
pub enum MacCall {
    Ready, Close, Resize { height: u32 }, KeysReady { opening: u64 },
    Search { seq: u64, query: String }, Open { token: String, in_finder: bool },
    Start { job: PageJob }, Approve { approval: Uuid }, Decline { approval: Uuid }, Stop { id: Uuid },
    List { approval: Uuid }, Undo { change_id: Uuid }, History, Show { page: Page },
    SetKey { key: String }, SetCap { usd: f64 }, SetThisMacOnly { on: bool }, SetFolders { folders: Vec<Folder> },
    SetHotkey { keys: String }, SetLogin { on: bool }, SetAutoUpdates { on: bool },
    TryAgain, StopHomebrew, SaveReport, OpenPrivacy, CheckUpdates, RemoveData, FinishWelcome,
}
#[serde(tag = "event", rename_all = "snake_case")]
pub enum MacEvent {
    Opened { opening: u64 }, State { state: PageState }, Found { seq: u64, files: Vec<PageFile>, ready: bool, refused: Vec<Folder>, ask: Option<AskRow> },
    Reply { reply: PageReply }, History { items: Vec<PageChange> }, Trouble { trouble: PageTrouble }, Note { text: String },
}
pub struct PageFile { pub token: String, pub name: String, pub folder: String }
```

`calls.rs` mirrors the `pikko-ipc` types it shows (`Folder`, `AskRow`, `AppProblem`, …) with the same shapes, because `pikko-ipc` stays free of `ts-rs`; `desktop/bridge/src/home.rs` does the same. `PageReply` mirrors `AppReply` with `files: Vec<PageFile>` in place of paths. `PageJob` mirrors `AppJob`. `PageState` adds `hotkey`, `login`, `features`, `updates`. Pages call `window.ipc.postMessage(JSON)`; the app calls `window.__plutos.onEvent(text)`.

*Copy* (drawings 1 and 2): placeholder “What do you need?”; heading “Try one of these”; “Tidy my Downloads folder” T, “Write a document” W, “Find a file” F; footers “Nothing is sent until you press Return” and “esc to close”; headings “Files” and “Or ask”; “Open”; “Ask Plutos: “…””; “File search never leaves your Mac”; “↑↓ choose”, “⌘↩ show in Finder”; tags “on this Mac” and “cloud”. Nothing found: “No file with that name in Downloads, Documents or Desktop.” (naming only the allowed ones). Still looking: “Looking through your folders…”. Refused: “macOS won't let Plutos see your Documents folder.” with the button “Open System Settings”. Won't start: “Plutos couldn't start”, “Try again”, “Save a report” (this last button appears with Task 19, which makes it work). Homebrew: “The Homebrew version of the assistant is running. This app brings its own, and only one can run at a time. Your settings and history stay.” with “Stop the Homebrew one” and “Not now”. Another copy: “Another copy of the assistant is running. Quit it, then try again.”

- [ ] **Step 1: Failing tests** in `macbar.spec.ts`
  - `empty bar offers the three jobs` (those whose feature is on: until Tasks 13 and 16 only “Find a file”), and T, W, F choose them only while the field is empty.
  - `typing shows files and sends nothing`: after typing, the only calls are `search`; no `start`.
  - `old answers are ignored`: `Found{seq:1}` arriving after `seq:2` changes nothing.
  - `return opens, command return shows in finder`, for the chosen row, with arrow keys; `escape closes`.
  - `the page never sees a path`: the recorded events and the page's text contain no `/Users`.
  - `losing focus keeps the words` (Review Focus 2): `Opened` again within 60 s keeps the text; after 60 s with nothing running it starts empty.
  - `a name with markup or direction marks is shown as text`: `<img src=x>.pdf` and one with U+202E, each inside `<bdi>`.
  - `refused folder, won't start, Homebrew, another copy` show their copy and buttons.
  - `axe finds nothing` on every state; the list is a `listbox` with `aria-activedescendant`, and result counts are announced. Reduced motion, more contrast, and goldens for drawings 1 and 2.
  - In `shell`'s tests: `macbar_is_not_embedded_in_the_linux_shell`.
- [ ] **Step 2:** `UI tests/macbar.spec.ts`. Expected: fails. **Step 3:** Implement with the existing tokens, `LogoMark`, `Button`, `Chip` and `Icon`. `Esc` is our own key handler. Text with U+200C and U+200D stays whole.
- [ ] **Step 4:** `UI tests/macbar.spec.ts` and `MAC -p plutos-mac --test bindings` (fails if the generated files are out of date). Expected: pass. **Step 5:** Commit, with the goldens made in the UI image.

### Task 7: Window, hotkey and menu bar icon

**Files:**
- Create: `mac/app/src/main.rs`, `host.rs`, `tokens.rs`, `settings.rs`, `native/{mod,panel,webview,tray,hotkey}.rs`, `mac/app/build.rs`, `mac/app/Info.plist.in`; Test: `mac/app/tests/host.rs`
- Use: `desktop/fonts/unbounded/Unbounded-VF.ttf`, `mobile/assets/fonts/Inter-*.ttf` (both OFL), `brand/plutos-mark-ink.svg` (one colour, for the menu bar)

**Interfaces:**
- Consumes: Tasks 5 and 6.
- Produces: `FileTokens::give(&mut self, path: PathBuf) -> String`, `FileTokens::path(&self, token: &str) -> Option<&Path>`, `FileTokens::forget(&mut self)`; `Host::handle(&mut self, MacCall) -> Vec<HostAction>`; `Bar::{open, close, toggle, resize}`; `AppSettings { hotkey, login, welcomed, auto_updates }` in `~/Library/Application Support/Plutos/app.json`; `default_hotkey(raycast: bool) -> &'static str` (`"alt+space"`, `"alt+shift+space"`).

How the panel is made (checked in the crates' source):
- `define_class!` a subclass of `NSPanel` whose `canBecomeKeyWindow` is true and `canBecomeMainWindow` is false. Style `Borderless | NonactivatingPanel`; behaviour `CanJoinAllSpaces | FullScreenAuxiliary | Stationary | IgnoresCycle`; level `NSStatusWindowLevel`; `hidesOnDeactivate` false.
- Make it, and load the page, at start and keep both. Opening only moves it to `NSScreen.mainScreen` (the screen with the keyboard), orders it to the front and makes it key. This is what makes 150 ms possible.
- `wry` builds on the panel's content view, `with_focused(false)`, transparent, scheme `plutos://app/` serving the embedded page with `Content-Security-Policy: default-src plutos:; connect-src 'none'`. Refuse every other address and every new window; no developer tools in release builds.
- Give the app an Edit menu (Cut, Copy, Paste, Select all, Undo). Without one those keys do nothing in a web view. If they don't reach it because the app isn't active, send them on from the panel's `performKeyEquivalent`.
- Losing key status closes the bar. The app behind never stopped being active, so it has the keyboard again.

*Copy*, menu: “Ready” (or “Working…”, “Not running”), “Ask Plutos”, “This Mac only” with a tick, “Try Plutos OS…”, “Quit Plutos”. “History and Undo” comes with Task 13 and “Settings…” with Task 17. If the hotkey is taken, the other default is used: “Another app uses ⌥ Space, so press ⌥ ⇧ Space to open Plutos.” From Task 18 it ends with “You can change it in Settings.” “Try Plutos OS…” opens `https://plutos-operating-system.github.io`.

- [ ] **Step 1: Failing tests** in `tests/host.rs`, no screen needed
  - `a_token_opens_only_what_was_handed_out`: an unknown token, or one from a forgotten search, gives no action.
  - `paths_never_go_to_the_page`: `Found` with a path becomes token, name and folder (`Documents/House`, never the home folder).
  - `only_files_from_agentd_are_opened`.
  - `raycast_moves_the_hotkey`: with `com.raycast.macos` installed the default is `alt+shift+space`.
  - `closing_doesnt_stop_a_run`: `Close` while a run is open sends no `Cancel`.
  - `a_broken_settings_file_gives_the_defaults`; `a_taken_hotkey_falls_back_and_says_so`.
  - `the_web_view_is_built_unfocused`: a test of the builder's settings, so the app never takes the keyboard at start.
- [ ] **Step 2:** `MAC -p plutos-mac --test host`. Expected: fails. **Step 3:** Implement. `build.rs` embeds `dist/macbar` and the fonts, with `PIKKO_UI_DIST` as in `desktop/shell/build.rs`. `NSWorkspace` opens files, and shows them in Finder. `Info.plist` has `LSUIElement`, and the three folder sentences: “Plutos looks here for files you ask for, and tidies this folder when you ask.”
- [ ] **Step 4:** Run the tests. Until Task 18, `folders == None` makes the app send `SetFolders` with all three once; macOS still asks for each. **Step 5:** Commit.

### Task 8: A copy to try, and the smoke test

**Files:**
- Create: `mac/dev.sh`, `mac/bundle.sh`, `mac/ci-test.sh`, `mac/app/src/smoke.rs`
- Modify: `.github/workflows/ci.yml` (job `mac-app`; `mac` in the `cargo fmt` loop, line 156), `tools/full-test.sh:40`, `tools/third-party-notices.sh` and the `notices` job (`mac/Cargo.toml`, read for the Mac target: the script filters on one Linux target today), `core/packaging/THIRD-PARTY-NOTICES.txt`

**Interfaces:** Produces: `mac/bundle.sh --out DIR [--dev] [--target T]...` makes `Plutos.app` with `Contents/MacOS/{Plutos,agentd,pikko,pikko-export}`; `mac/dev.sh {run|stop|clean} [--real]`; `Plutos --smoke OUT.json` (debug builds only).

- [ ] **Step 1: Failing smoke test.** `mac/ci-test.sh` builds the dev app and runs `Plutos --smoke` against `agentd --fake-system --fake-cloud` with its own socket. It must:
  - open the bar through the hotkey's own code path 20 times, each time sending one real key event to the panel and waiting for the page to say it arrived in the field (`KeysReady`); write each time;
  - type “report”, and see `report.pdf` in the page;
  - open the bar again after a simulated loss of focus during a running search, and find the words still there (Review Focus 2);
  - fail if the middle opening time is over 150 ms. Also print the slowest.
- [ ] **Step 2:** `tools/remote-test.sh --runner macos-15 --label mac-smoke -- mac/ci-test.sh`. Expected: fails (no smoke mode). **Step 3:** Implement `--smoke` and the scripts. Sign ad hoc (`codesign -s -`): Apple chips refuse unsigned programs. If the first paint is slow because macOS pauses a hidden web view, keep the panel ordered in, invisible and ignoring the mouse, instead of ordering it out, and make sure it never holds the keyboard.
- [ ] **Step 4:** Run on both `macos-15` and `macos-15-intel`. Expected: pass on both, with the times in the log. Add the CI job for both, uploading the dev app as an artifact.
- [ ] **Step 5:** Commit.

**Milestone 1 is done when the founder can do this on this Mac:**

```bash
cd /Users/arunachalamk/code/pikko-macapp
mac/dev.sh run      # builds (a few GB until you clean), makes "Plutos Dev.app" and starts it
mac/dev.sh stop     # quits it and its agentd
mac/dev.sh clean    # removes the build, the app and its private data; leaves the practice folder
```

- Needs Rust 1.93 and Node, which `dev.sh` checks first. It also stops if less than 10 GB is free.
- **It can't disturb a Homebrew agentd.** “Plutos Dev” has its own bundle id (`org.plutos.mac.dev`), its own socket, settings, history and log in `~/Library/Caches/plutos-dev`, and its own Keychain name (`pikko-dev`). It never looks at the usual socket, so it neither finds nor stops the Homebrew one.
- It works in a practice folder, `~/Plutos practice`, with `Downloads`, `Documents` and `Desktop` full of made-up files. `--real` uses the real three folders; macOS then asks for each, and asks again after every rebuild because the copy isn't signed.
- Test for `dev.sh`: `mac/dev.sh run --print` shows the environment; CI checks that the socket, config, data and Keychain name all differ from the normal ones.

---

# Milestone 2: tidying, with Stop and Undo

### Task 9: Request ids, Stop and real steps

**Files:**
- Create: `core/pikko-agent/src/app/runs.rs`; Test: `core/pikko-agent/tests/app_runs.rs`
- Modify: `core/pikko-agent/src/app/mod.rs`, `service.rs`, `core/agentd/src/main.rs` (`serve_connection`, around the `Ask { stream: true }` arm), `core/pikko-agent/src/standing.rs` only if `StopFlag::stop` isn't public

**Interfaces:** Produces:

```rust
pub struct RunHandle { pub id: Uuid, stop: Arc<StopFlag>, steps: StepSender }   // Clone
impl RunHandle {
    pub fn stopped(&self) -> bool;
    pub async fn until_stopped(&self);
    pub fn step(&self, steps: &[String], now: u32, place: Where);
}
tokio::task_local! { pub static APP_RUN: RunHandle; }
impl Runs {
    pub fn begin(&self, id: Uuid, changes: bool) -> Result<RunGuard, AppProblem>;  // Busy
    pub fn cancel(&self, id: Uuid) -> bool;
    pub fn stop_all(&self);
}
```

`Cancel` comes on another connection: agentd doesn't read a connection while it is answering on it. Steps go only to the connection that asked, at most 10 a second, always including the last; never to subscribers, because they can name things. One run that changes things at a time; questions may run beside it.

- [ ] **Step 1: Failing tests**
  - `cancel_reaches_a_run_on_another_connection` (real agentd); `cancel_of_an_unknown_or_finished_id_is_false_and_harmless`.
  - `a_cancel_before_the_ask_is_remembered`: `Cancel` that overtakes its `Ask` stops it at once (remember the last 16 ids).
  - `the_same_id_twice_runs_once` and `a_second_changing_run_is_refused` with `Busy` (Review Focus 5).
  - `steps_arrive_before_the_answer_and_only_there`: a subscriber on another connection gets none.
  - `the_run_goes_on_when_the_client_leaves`, and `State.running` names it.
  - `old_ask_streaming_is_unchanged`: the existing `Ask{stream:true}` output is byte for byte the same.
- [ ] **Step 2:** `CORE -p pikko-agent --test app_runs`. Expected: fails. **Step 3:** Implement. agentd runs on one thread, so anything slow in a tool goes through `spawn_blocking`, or Stop can't be heard. Task locals don't follow it there: pass a clone of `RunHandle`.
- [ ] **Step 4:** `CORE -p pikko-agent --test app_runs`, `CORE -p agentd`. Expected: pass. **Step 5:** Commit.

*Copy*, busy: “I'm still working on the last thing. Stop it first, or wait.”

### Task 10: The journal, ready for everyday use

**Files:**
- Modify: `core/pikko-agent/src/journal.rs`, `core/agentd/src/main.rs:225-420`, `core/pikko-agent/src/service.rs`
- Test: `core/pikko-agent/tests/journal.rs`, `core/pikko-agent/tests/journal_app.rs` (new)

**Interfaces:** Produces: `enum RunKind { Agent, App }` (`RunMeta.kind`, serde default `Agent`); `Journal::begin_app_run(&self, label: &str) -> Result<RunCtx, JournalError>`; `Limits.per_run_folders: usize` (32); `Journal::app_runs(&self) -> Vec<RunMeta>`.

What is wrong today, and the rule:

| Today | Rule |
|---|---|
| Opens only in agent mode (`main.rs:220`) | Opens whenever the app part is on. Agent mode's tools, `agent_mode` feature and review cards still need agent mode |
| `check_count` (`journal.rs:948`) counts made folders, so 300 files and 3 folders fail | Folders count towards their own limit |
| `relocate` (`:1149`) picks a free name, then renames; a file that appears in between is replaced | A move that fails if the name is taken, then the next number. The same in undo |
| Undoing a move (`:1457`) never checks whether the file changed | In an `App` run, a file whose size or changed time differs stays (`Conflict`). Agent runs keep today's rule |
| A made folder holding only Finder's `.DS_Store` counts as not empty | Counts as empty |
| `append_line` (`:489`) after a half-written last line joins two records | On open, cut a half-written last line. After a failed append, cut the file back to where it was |
| Reviews, nudges and the 30-day sweep apply to every run | `App` runs have no review or nudge. They hold no copies, so their undo isn't dropped after 30 days; files set aside by an undo still are |

- [ ] **Step 1: Failing tests** in `journal_app.rs`, one per row, and
  - `three_hundred_files_and_ten_folders_fit`; `the_301st_file_is_refused`.
  - `a_file_that_appears_at_the_last_moment_is_not_replaced`: a hook creates the target between the choice of name and the move; both files exist after.
  - `a_crash_after_each_step_recovers`: each failpoint (`after_plan`, `after_apply`, `after_undo`) in a child process; after opening again every file is in exactly one place and undo puts all back.
  - `a_full_disk_stops_cleanly`: a failpoint makes `append_line` write half a line and fail; the next open works and no earlier record is lost. On Macs in CI, repeat on a 5 MB disk image made with `hdiutil`.
  - `old_run_files_still_open`: a run file from 0.4.0 (add one to `tests/fixtures`) loads with `kind == Agent`.
  - `agent_mode_off_has_no_agent_tools_though_the_journal_is_open`.
- [ ] **Step 2:** `CORE -p pikko-agent --test journal_app`. Expected: fails. **Step 3:** Implement. Moves stay on one disk, as today.
- [ ] **Step 4:** `CORE -p pikko-agent --test journal --test journal_app --test run_grant`. Expected: pass, the old tests unchanged. **Step 5:** Commit.

### Task 11: The tidy tool

**Files:**
- Create: `core/pikko-agent/src/app/kinds.rs`, `core/pikko-agent/src/tools/files_tidy.rs`; Test: `core/pikko-agent/tests/files_tidy.rs`
- Modify: `core/pikko-agent/src/tool.rs`, `executor.rs` (`tool_schemas`, a check for model calls), `service.rs` (where model replies become calls), `app/mod.rs`, `core/agentd/src/main.rs`

**Interfaces:**
- Consumes: `RunHandle` (9), `Journal::begin_app_run`, `create`, `relocate` (10).
- Produces: `Tool::offered(&self) -> bool { true }`: false hides a tool from models, and a model that names it anyway is refused. `kinds::kind_of(name: &str) -> Option<&'static Kind>`, `struct Kind { folder, one, many, types }`. `files_tidy::scan(folder: Folder, dir: &Path, now: SystemTime) -> Result<TidyList, AppProblem>`. Feature `app_tidy`.

**The folders and file types** (compared in lower case, by the last part of the name; `.tar.gz` goes by `gz`):

| Folder | “1 …” / “23 …” | Types |
|---|---|---|
| `PDFs` | PDF / PDFs | pdf |
| `Pictures` | picture / pictures | jpg jpeg png gif webp heic heif avif tif tiff bmp svg cr2 cr3 nef arw dng raf |
| `Videos` | video / videos | mp4 mov m4v mkv webm avi |
| `Music` | sound file / sound files | mp3 m4a aac wav flac aif aiff ogg opus |
| `Word and text` | document / documents | doc docx odt rtf txt md pages |
| `Spreadsheets` | spreadsheet / spreadsheets | xls xlsx ods csv tsv numbers |
| `Presentations` | presentation / presentations | ppt pptx odp |
| `Installers` | installer / installers | dmg pkg mpkg iso |
| `Zip files` | zip file / zip files | zip rar 7z tar gz tgz bz2 xz |
| `Books` | book / books | epub mobi azw3 |

Every other type stays where it is. `.key` stays too: it can be a Keynote file or a security key.

**What stays:** folders and anything that is a folder underneath (apps, packages); links and Finder aliases; names starting with a dot; `.crdownload .part .partial .download .opdownload .tmp .aria2`; a file with a neighbour `<its name>.part` or `.crdownload`; anything changed in the last 10 seconds. Files are never opened or read, so files still in iCloud move without downloading.

**How it runs:** `Ask{Tidy}` scans and submits a `files.tidy` call whose arguments hold the whole frozen list (name, size, changed time, inode, group). Its action is `files.move`: always asks first, undone by the journal. `List` reads the same waiting call, so what is shown is what is done. On the yes, each file is checked against the list just before it moves. An existing folder is used if it is a real folder, under the name it already has (`pdfs`). If a file or link has that name, the new folder gets a number.

*Copy:* summary “I'll move 41 files. This is exactly what goes where.” (one file: “I'll move 1 file. …”); group “23 PDFs” to “Downloads/PDFs”; button “Move 41 files” (“Move 1 file”); over 300: “These are the oldest 300. 57 more are left for next time.”; step “Moving 12 of 41 files”; nothing to do: “Nothing to tidy. There are no loose files in Downloads that I know where to put.”; done “Done. 41 files moved.” with “Your Downloads folder is sorted into 3 folders”; files that changed: “I left 2 alone because they changed after I made the list: “a.pdf” and “b.pdf”.” (name three, then “and 4 more”); stopped “Stopped. 17 files moved, 24 left where they were.”; full disk “Your disk is full, so I stopped. 17 files moved, 24 left where they were.”; old list “That list is out of date, so nothing was moved. Ask again for a new one.”

- [ ] **Step 1: Failing tests**
  - `every_type_goes_where_the_table_says`; `what_stays_stays` (one of each kind above, including a file changed 3 seconds ago, Review Focus 4).
  - `nothing_moves_before_the_yes`, even when the person's own setting for `files.move` is “just do it”.
  - `the_list_is_the_whole_list`: 41 files give 41 `ListFile`s, and the groups add up to 41.
  - `takes_the_oldest_300_and_says_what_is_left` (357 files).
  - `a_taken_name_gets_a_number`: `PDFs/bill.pdf` exists, so the new one is `bill (2).pdf` and the old one is unchanged; also two names that differ only in case or in accent form.
  - `a_file_changed_after_the_list_is_left_and_named`; the same for one that is gone, or was swapped for a link.
  - `stop_after_17_keeps_17_as_one_change`: one history entry, one undo puts back 17.
  - `stop_is_heard_while_files_move`: `Cancel` over the socket ends a 300-file tidy before its end.
  - `a_crash_midway_loses_nothing` (failpoint in a child process): every file is in exactly one place, and the journal knows which moved. Task 12 adds its Undo.
  - `a_full_disk_midway`, `tamil_and_emoji_names`, `a_link_named_PDFs_is_not_followed`, `a_refused_folder_is_named` (`FolderRefused`).
  - `an_old_list_moves_nothing` (Review Focus 3): past the 10 minutes, and after an agentd restart, the answer is `ListExpired`.
  - `models_cannot_see_or_call_it`, through `Ask`, `Invoke` and a standing job.
  - `the_app_reaches_only_its_own_tools`: `App` `Approve` and `List`, given a waiting question from another tool (`storage.cleanup`), answer `ListExpired`, and that question is still waiting.
  - On macOS: `a_file_in_icloud_is_not_downloaded`: a file whose `SF_DATALESS` check is faked through the scan's `stat` hook is listed, and no file is opened (count opens through the hook).
- [ ] **Step 2:** `CORE -p pikko-agent --test files_tidy`. Expected: fails. **Step 3:** Implement. Each move runs in `spawn_blocking`; between files check `stopped()`. End the run once, whatever happened.
- [ ] **Step 4:** Run it here and with `--runner macos-15`. Expected: pass. **Step 5:** Commit.

### Task 12: Undo that says what it left, and History after a restart

**Files:**
- Modify: `core/pikko-agent/src/undo.rs` (`restore_journal`, `is_journal_action`), `executor.rs` (`load_history`, `restore_claimed`), `service.rs` (`undo_response`), `core/agentd/src/main.rs` (both `load_history` calls)
- Test: `core/pikko-agent/tests/app_undo.rs`, `core/agentd/tests/app_socket.rs`

**Interfaces:** Produces: `struct UndoReport { put_back: u32, left: Vec<LeftFile> }`, `struct LeftFile { name: String, why: String, again: bool }`; `UndoStore::restore_reported(&self, &Snapshot) -> Result<UndoReport, UndoError>` (default: calls `restore`, empty report; `RoutedUndo` passes it on); `Executor::load_journal(&self, &Journal)`. The existing `Undo` answers `Done` with the words in `message` and `{"put_back":39,"left":[{"name":…,"why":…}]}` in `result`, so an older `pikko` shows it too.

A change counts as undone when nothing left could work on a second try (`again: false`: changed, moved, gone). If a file failed for a passing reason, such as a folder macOS refused, the change stays undoable and the next Undo does only what is left.

*Copy:* “Put back 41 files.”; “Put back 39 files. I left 2 where they are: “bill.pdf” (you changed it after I moved it), “trip.jpg” (it isn't in Downloads/Pictures any more).”; a taken old place: “(there is another file at the old place, so it is called “bill (2).pdf”)”.

- [ ] **Step 1: Failing tests**
  - `undo_puts_all_back_and_removes_empty_folders`; a folder the person put something in stays, and so does one that was there before.
  - `changed_and_moved_files_are_left_and_named_and_the_rest_goes_back`.
  - `undo_twice_at_once_does_it_once` (Review Focus 5); the second answer is the existing “already” answer.
  - `history_after_a_restart_lists_and_undoes_a_tidy`: real agentd, tidy, kill it, start again, `History`, `Undo`; files are back. Also with agent mode on and off.
  - `an_undone_change_is_not_offered_again_after_a_restart`.
  - `a_crashed_tidy_shows_what_it_moved`: “Tidied Downloads: 17 files moved”.
  - `agent_mode_undo_is_unchanged`: the existing tests pass untouched.
- [ ] **Step 2:** `CORE -p pikko-agent --test app_undo`. Expected: fails. **Step 3:** Implement; loaded changes use the run's id as their change id, so it stays the same after every restart.
- [ ] **Step 4:** `CORE -p pikko-agent`, `CORE -p agentd`, `CORE -p pikko-cli`. Expected: pass. **Step 5:** Commit.

### Task 13: The list, the steps, Done and History on screen

**Files:**
- Create: `desktop/ui/src/surfaces/macbar/{List.tsx,Work.tsx,History.tsx}`, `desktop/ui/tests/macbar-tidy.spec.ts`, `mac/app/src/native/{notify,window}.rs`
- Modify: `state.ts`, `Bar.tsx`, `mac/app/src/host.rs`, `native/tray.rs`

**Interfaces:** Consumes: `Asking`, `List`, `Step`, `Done`, `Stopped`, `Problem` (2), feature `app_tidy`. Produces: an ordinary `tao` window for the History, Settings and Welcome pages (`#history`, `#settings`, `#welcome` of the same surface).

*Copy* (drawings 3, 4 and 5): “See them”, “Hide them”, “Not now”, “Stop”, “You can close the bar. It keeps going.”, “Show in Finder”, “OK”, “Undo”. While stopping: “Stopping after this file…”. Choosing another folder: “Tidy Downloads”, “Tidy Documents”, “Tidy Desktop” (allowed ones only). Notification: title “Plutos”, text the done message; it never names files. History: title “History and Undo”, empty “Nothing yet. What Plutos changes shows up here.”, buttons “Undo” and, after it, the word “Put back”. History shows what `pikko history` shows, so a change made from the terminal can be there too. If its undo asks a question first (`NeedsApproval`), show that question with its own button and “Not now”.

- [ ] **Step 1: Failing tests**
  - `the list is grouped and see them shows every file` (300 rows, scrolls, keyboard reaches all).
  - `return on the list doesn't approve by accident`: focus starts on “Not now”; a Return still held from the question does nothing.
  - `pressing move twice sends one approve`; `an old list offers a new one` (Review Focus 3).
  - `steps show done, now and waiting`; `stop turns into stopping and can't be pressed twice`.
  - `closing and opening shows the same run` and then its Done.
  - `undo shows what was left and why`.
  - `history lists, undoes one, and marks it put back`.
  - axe, VoiceOver names and live messages (a step is announced at most every 3 seconds), goldens for drawings 3, 4 and 5.
  - In `tests/host.rs`: `the_icon_is_busy_only_while_a_run_is`; `a_notification_only_when_the_bar_is_closed`; `quitting_during_a_run_stops_after_the_current_file`.
- [ ] **Step 2:** `UI tests/macbar-tidy.spec.ts`. Expected: fails. **Step 3:** Implement. Ask for permission to notify the first time a run is still going when the bar closes, never at start.
- [ ] **Step 4:** Run the page tests, `MAC -p plutos-mac`, and the smoke test with one tidy and one undo added. Expected: pass. **Step 5:** Commit.

**Milestone 2 is done when** `mac/dev.sh run` tidies `~/Plutos practice/Downloads`, Stop leaves a clear result, and Undo puts everything back after `mac/dev.sh stop` and `run`.

---

# Milestone 3: writing, the cloud key and questions

### Task 14: Writing a document

**Files:**
- Create: `core/pikko-agent/src/app/problem.rs`, `core/pikko-agent/src/tools/docs_write.rs`; Test: `core/pikko-agent/tests/docs_write.rs`
- Modify: `mac/app/src/host.rs`, `core/pikko-agent/src/generate/mod.rs`, `model.rs`, `tier.rs` (`docs.write` just does it), `undo.rs` (`is_journal_action` adds `docs.write`), `tools/docs.rs` (`file_stem` shared), `core/agentd/src/{main,fake}.rs`

**Interfaces:**
- Consumes: `RunHandle`, `Journal::begin_app_run`.
- Produces: `ModelChooser::cloud_for(&self, job: Job, key_wait: Duration) -> Result<Arc<dyn ChatClient>, AppProblem>`; `generate::generate_strict(client: &dyn ChatClient, kind: Kind, prompt: &str) -> Result<Container, AppProblem>`; `problem::words(AppProblem) -> &'static str`; `export_program() -> PathBuf`; `DocsWrite` (tool `docs.write`, `offered()` false); feature `app_write`.

Order inside the tool: get the model, or say why not; ask it and repair once, as `generate_noted` does, but **never with a template**; make the Word file in a temporary folder of the app's data; check Stop; then put both files in place through the journal, the original first. The original goes to `<data>/documents/<name>.pikkodoc`, the Word file to `Documents/<name>.docx`. Stop or a failure before that last part leaves nothing; after it, the answer is `Done`, not `Stopped`.

`export_program()` is `pikko-export` beside agentd's own program if it is there, otherwise the bare name as today. `docs.export` uses it too. This wait for the key is 60 s, because macOS may be asking the person; the 5 s elsewhere stays.

| Problem | From | *Copy* |
|---|---|---|
| `NoKey` | no key saved | “Writing needs a cloud model” (drawing 6, Task 17) |
| `KeyRefused` | 401, 403 | “Your cloud model didn't accept the key. Check it in Settings.” |
| `MonthlyLimit` | `CapReached`, nothing remaining | “You've reached the monthly limit you set. Raise it in Settings, or wait until next month.” |
| `Offline` | `Unreachable` | “I couldn't reach your cloud model. Check the internet connection and try again.” |
| `ThisMacOnly` | the switch is on | “‘This Mac only’ is on, and writing needs a cloud model. Turn it off to write.” |
| `Keychain` | no answer in time, or denied | “macOS didn't let me read your key from the Keychain. Try again, and choose Always Allow.” |
| `OutOfCredit` | 402 | “Your cloud account is out of credit. Add some with the company you got the key from.” |
| `CloudBusy` | 429, 5xx | “Your cloud model is busy. Try again in a minute.” |
| `BadAnswer` | `BadReply`, still broken after one repair | “The answer didn't make a proper document, so I saved nothing. Try again, or say it another way.” |
| `SaveFailed` | the export or the save failed | “I couldn't save the document in Documents, so nothing was added.” |

Steps: “Asked your cloud model”, “Writing the letter”, “Save it in Documents as a Word document”. “letter” is the word from the request (letter, report, page, invitation, …), otherwise “document”. Done: “Done. “Street party” is in Documents.” with “It's open in the app you use for Word documents.”; stopped: “Stopped. Nothing was saved.”; undo: “Removed the document.”, or if the Word file was edited “I left “Street party” in Documents because you changed it.”

- [ ] **Step 1: Failing tests**
  - `each_problem_is_told_apart_and_nothing_is_saved`: one case per row, with `wiremock`; Documents and the app's data are empty after each.
  - `never_a_template`: with no model, the old `docs.create` still gives its template and `docs.write` doesn't.
  - `writes_one_word_file_and_keeps_the_original`; `a_taken_name_gets_a_number`.
  - `stop_while_waiting_saves_nothing` and drops the request; `stop_after_saving_is_done` (Review Focus 5).
  - `one_undo_removes_both`; `an_edited_word_file_stays_and_is_named`; both after a restart too.
  - `a_crash_between_the_two_files_can_be_undone`.
  - `export_is_started_by_its_full_path_when_it_is_there`.
  - `the_key_is_in_no_message_log_or_error`.
  - In `mac/app/tests/host.rs`: `a_finished_document_opens_once`, with the bar open or closed, and not again when the bar is next opened.
- [ ] **Step 2:** `CORE -p pikko-agent --test docs_write`. Expected: fails. **Step 3:** Implement. Teach `FakeCloud` one fixed document.
- [ ] **Step 4:** Run the tests, and `CORE -p pikko-agent --test docs_tools --test generate` unchanged. Expected: pass. **Step 5:** Commit.

### Task 15: Other questions

**Files:**
- Create: `core/pikko-agent/src/app/question.rs`; Test: `core/pikko-agent/tests/app_question.rs`
- Modify: `core/pikko-agent/src/app/mod.rs`, `model.rs`

**Interfaces:** Produces: `ModelChooser::local_ready(&self) -> bool` (asks the local server for its model list, 300 ms, remembered for 10 s; true only if the model we would use is in it); `AppState.question`, `AppState.write`, `AppState.write_problem`; feature `app_question`.

Where a question goes: Ollama if it is ready; else the cloud if there is a key and “This Mac only” is off; else a problem. The model gets **no tools**, so it can't change anything. `Ask` carries the place the page showed. If it would now be a different one, agentd sends nothing and answers `PlaceChanged`. If Ollama fails midway, that is a problem too, never a quiet switch to the cloud. The answer is at most 600 words, as plain text.

*Copy:* neither: “To answer questions I need Ollama on this Mac, or a cloud model key.” with “Add a key”; with “This Mac only” on: “‘This Mac only’ is on, and I can't find Ollama on this Mac.”; changed: “Where this would be answered has changed. Look at the label, then press Return again.”; Ollama failed: “The model on this Mac didn't answer. Try again.”

- [ ] **Step 1: Failing tests**
  - `local_first`, `cloud_when_there_is_no_local`, `neither_says_what_is_needed`.
  - `a_server_without_our_model_is_not_ready`.
  - `this_mac_only_never_reaches_the_cloud`: the pretend cloud counts 0 requests.
  - `a_changed_place_sends_nothing` (Review Focus 1): shown “on this Mac”, Ollama gone, key saved, so 0 cloud requests and `PlaceChanged`. And the other way round.
  - `a_failing_local_model_does_not_switch_to_the_cloud`.
  - `a_question_changes_nothing`: a model reply with tool calls is shown as “The answer didn't make sense. Try again.” and no tool runs.
  - `stop_ends_a_question`.
- [ ] **Step 2:** `CORE -p pikko-agent --test app_question`. Expected: fails. **Step 3:** Implement. `State` never waits more than 300 ms. **Step 4:** Run. Expected: pass. **Step 5:** Commit.

### Task 16: Knowing which job is meant

**Files:**
- Modify: `core/pikko-agent/src/router.rs:64` (`making`), `app/mod.rs` (`Found.ask`), `desktop/ui/src/surfaces/macbar/{Bar,Files}.tsx`
- Test: `core/pikko-agent/tests/app_job.rs`, the unit tests in `router.rs`, `desktop/ui/tests/macbar-ask.spec.ts`

**Interfaces:** Produces: `router::app_job(text: &str, allowed: &[Folder]) -> AskRow` (without the place) and `router::doc_word(text: &str) -> &'static str`.

Rules: “tidy”, “sort”, “organise”, “organize”, “clean up” with the name of an allowed folder is `Tidy`. A making word (make, create, write, draft, prepare, compose) followed within six words by a document word (document, doc, letter, report, page, note, essay, invitation, invite, notice, flyer, agenda, plan, list, speech, poem, story, recipe, email, message) is `Write`. Everything else is a `Question`. “How do I write a letter?” is a question: a question word first, or a final “?”, wins over `Write`. The same new document words are added to `making` for everyone, so `pikko ask` recognises them too; sheets, slides and apps there stay as they are.

*Copy* of the row: “Tidy Downloads”, “Write a document: “…””, “Ask Plutos: “…””, each with its place tag. After W: placeholder “What should I write?”.

- [ ] **Step 1: Failing tests**
  - `write one page about our street party` is `Write`, with the word “page”; a table of 20 sentences in all three kinds, with “tidy my downloads”, “rental contract” (question), “how do I write a letter?” (question), “draft a letter to my landlord”, “sort Downloads”, and “sort my photos” (question: it isn't an allowed folder).
  - Every existing router test passes unchanged.
  - Page: `the row names the job and the place before return`; `return on it sends that job with that place`; `when the place changes the row changes and nothing is sent` (Review Focus 1); `with no files the ask row is chosen, with files the first file is`; `an answer shows its place`, and is announced.
- [ ] **Step 2:** `CORE -p pikko-agent --test app_job`. Expected: fails. **Step 3:** Implement. **Step 4:** Run it and `UI tests/macbar-ask.spec.ts`. Expected: pass. **Step 5:** Commit.

### Task 17: The cloud key and Settings

**Files:**
- Create: `desktop/ui/src/surfaces/macbar/{Key.tsx,Settings.tsx}`, `desktop/ui/tests/macbar-key.spec.ts`
- Modify: `Problem.tsx`, `mac/app/src/{host,calls}.rs`, `native/tray.rs`

**Interfaces:** Consumes: existing `SetCloudKey`, `SetCloudCap`, `SetDeviceOnly`, `Subscribe`; `AppProblem` (14, 15).

*Copy* (drawing 6): “Writing needs a cloud model”; “Add your own key once. It is kept in your Keychain, and you set a monthly limit. Finding and tidying files work without it.”; “Add a key”, “Not now”. Key page: title “Add a cloud model key”; field “OpenRouter key”; help “Get one at openrouter.ai. What you write goes to them, and they charge you for it.”; “Monthly limit” in US dollars, 5 filled in; “Save”; “Saved. Press Return to write it now.”; failed “macOS didn't save the key. Try again.”. Settings: “Folders Plutos may use”, “Cloud model key” (“Saved in your Keychain” / “None”), “Change”, “Monthly limit”, “This Mac only” with “Nothing is sent to the cloud. Writing doesn't work while this is on.”

- [ ] **Step 1: Failing tests**
  - `no key keeps the request and comes back to it`: after saving, the same words are there, and nothing is sent until Return.
  - `the key leaves the page once`: one `set_key` call; the field is then empty; no event, page text or stored value holds it, and the input is `type=password` with autocomplete off.
  - `every problem shows its words and keeps the request`: all rows of Task 14 and 15.
  - `this mac only` stays the same in the menu, Settings and after `pikko` changes it (through `Subscribe`).
  - In `tests/host.rs`: `the_key_is_wiped_and_never_logged`; `a_keychain_prompt_closing_the_bar_keeps_the_run` (Review Focus 2).
  - Goldens for drawing 6 and Settings; axe.
- [ ] **Step 2:** `UI tests/macbar-key.spec.ts`. Expected: fails. **Step 3:** Implement; the app wipes its copy after sending (`SecretString`).
- [ ] **Step 4:** Run the page and host tests; add “write one page about our street party” with the pretend cloud to the smoke test: a `.docx` appears, and Undo removes it. Expected: pass. **Step 5:** Commit.

**Milestone 3 is done when** the dev copy writes a Word document with the founder's own key, typed by him into the app, and Undo removes it.

---

# Milestone 4: a real app

Tasks 18 and 19 need nothing from the founder. The steps that do are marked: the last steps of Tasks 20, 21 and 22, and all of Task 23.

### Task 18: First run

**Files:**
- Create: `desktop/ui/src/surfaces/macbar/Welcome.tsx`, `desktop/ui/tests/macbar-welcome.spec.ts`, `mac/app/src/native/login.rs`
- Modify: `Settings.tsx`, `mac/app/src/{host,settings}.rs`, `native/hotkey.rs`; remove Task 7's automatic `SetFolders`

*Copy* (drawing 8): “Ask your Mac to do things”; “Finding and tidying files works right away.”; “Plutos may use these folders” / “Downloads, Documents and Desktop. Your Mac asks you to confirm each” / “Change”; “Add a cloud model key, for writing documents” / “Optional. Kept in your Keychain, with a monthly limit” / “Add”; “Open Plutos with” / “Change it if another app uses this” / “⌥ Space”; “Start”. While choosing a key: “Press the keys you want”. Not usable: “Use at least one of ⌘ ⌥ ⌃ with another key.” Taken: “Another app already uses that. Try a different one.” Settings adds: “Open Plutos with”, “Start Plutos when I log in” (off).

- [ ] **Step 1: Failing tests**
  - `one screen, and start works without touching anything`; `a folder turned off is not asked for and not searched`.
  - `raycast fills in option shift space`; `a taken or unusable hotkey is refused with its words`, and the old one keeps working.
  - `nothing starts at login until it is turned on` (`SMAppService` behind a trait); if macOS wants approval: “Turn Plutos on in System Settings, under Login Items.”
  - `closing the window without start asks again next time, and the hotkey doesn't work until then`.
  - `permission is asked for one folder at a time, after start`; a refusal shows the folder row from Task 6 and the others work.
- [ ] **Step 2:** `UI tests/macbar-welcome.spec.ts`. Expected: fails. **Step 3:** Implement. **Step 4:** Run; golden for drawing 8. Expected: pass. **Step 5:** Commit.

### Task 19: Saving a report, and removing Plutos's data

**Files:**
- Create: `mac/app/src/report.rs`; Test: `mac/app/tests/report.rs`, `core/pikko-agent/tests/app_remove.rs`
- Modify: `core/pikko-agent/src/app/mod.rs` (`RemoveData`), `secrets.rs` (`SecretStore::forget`), `Settings.tsx`, `host.rs`

`RemoveData` is done by agentd, which owns the data: it refuses while something runs, deletes the key, its settings, history, journal and document originals, answers `Ok` and exits. The app then deletes its own settings and log and quits. The person's files stay.

*Copy:* “Remove Plutos's data”; “This removes your cloud key, settings and history from this Mac, for the pikko command too. Undo will no longer work for past changes. Your own files stay where they are.”; “Remove”, “Keep it”. Report saved: “Saved. It has no file names and no key in it.”

- [ ] **Step 1: Failing tests:** `a_report_has_versions_and_the_log_but_no_names_paths_or_key` (a log seeded with a path, a file name and a key); `remove_deletes_what_it_says_and_nothing_else` (a home with other files is unchanged byte for byte, and a link inside the data folder isn't followed); `remove_is_refused_during_a_run`; `nothing_is_removed_without_the_second_yes` (page).
- [ ] **Step 2:** Run. Expected: fail. **Step 3:** Implement; the place to save the report is picked in macOS's own save window. agentd's log lines never name files: check the new ones. **Step 4:** Run. Expected: pass. **Step 5:** Commit.

### Task 20: Building, signing and the `.dmg`

**Files:**
- Create: `mac/sign.sh`, `mac/dmg.sh`, `mac/release-test.sh`, `.github/workflows/mac-release.yml`
- Modify: `mac/bundle.sh`, `core/packaging/release/workflow-test.sh`, `.github/workflows/ci.yml` (`packaging-scripts`)

**Interfaces:** Produces: `Plutos-<version>.dmg` with one app for both chips, `SHA256SUMS-mac-app.txt`; the Team ID is built in from `PLUTOS_TEAM_ID` for Task 21.

- [ ] **Step 1: Failing test** `mac/release-test.sh`, on a bundle signed ad hoc: all four programs have both `arm64` and `x86_64` (`lipo -archs`) and a minimum system of 14.0 (`vtool -show-build`); `Info.plist` has the release's version, `LSUIElement` and the three sentences; `pikko-export` makes a `.docx` from inside the bundle; the `.dmg` opens and holds the app and a link to Applications; `Plutos --smoke` isn't in a release build; no practice variable name appears in `agentd` (`strings`).
- [ ] **Step 2:** Run with `--runner macos-15`. Expected: fails. **Step 3:** Implement `bundle.sh --release` and `dmg.sh` (`hdiutil`), then `sign.sh`: each inner program first, then the app, `--options runtime --timestamp`, no entitlements. With no certificate it signs ad hoc and says so. Run again. Expected: pass on `macos-15`, and the app starts on `macos-15-intel`. Commit.
- [ ] **Step 4: BLOCKED ON FOUNDER.** He makes a GitHub environment `mac-release` with himself as reviewer, and puts these in it himself: `MACOS_CERT_P12_BASE64`, `MACOS_CERT_PASSWORD`, `MACOS_NOTARY_KEY_P8_BASE64`, `MACOS_NOTARY_KEY_ID`, `MACOS_NOTARY_ISSUER_ID`, and the variable `MACOS_TEAM_ID`. Nobody else sees or types them.
- [ ] **Step 5: BLOCKED ON FOUNDER (needs Step 4).** `mac-release.yml`, started by hand only: temporary keychain, sign, `xcrun notarytool submit --wait`, `xcrun stapler staple` for the app and the `.dmg`, delete the keychain even after a failure. Check with `codesign --verify --deep --strict` and `spctl --assess --type execute`, both expecting “accepted”. The `.dmg` is an artifact of the run, not a release.
- [ ] **Step 6:** `workflow-test.sh` checks: started by hand only, uses the environment, no secret is echoed, no pull request can start it. Commit.

### Task 21: Updates

**Files:**
- Create: `mac/app/src/updates.rs`; Test: `mac/app/tests/updates.rs`
- Modify: `host.rs`, `Settings.tsx`, `main.rs` (`--finish-update`)

**Interfaces:** Consumes: `pikko_agent::updates::{Version, LATEST_RELEASE_URL}`. Produces: `decide(current: &Version, release: &Release, cask: bool) -> UpdateStep`; `trait Checks { fn signed_by_us(&self, app: &Path) -> bool; fn notarized(&self, app: &Path) -> bool; }`.

Order: look once a day and when asked; take only a newer full release that has a `Plutos-<version>.dmg`; download to the app's cache; mount read-only, copy the app out; check the signature against our Team ID (`codesign --verify --deep --strict -R '=anchor apple generic and certificate leaf[subject.OU] = "<team>"'`), the notarization (`spctl --assess`), the bundle id and the version; keep it for the next quit. At quit, a copy of the new app started with `--finish-update` waits for the old one to end, swaps the two folders with `renamex_np(RENAME_SWAP)`, and keeps the old one until the new one has started once.

Homebrew looks after its own copies: if `Caskroom/plutos` is in either Homebrew folder, the app never downloads.

*Copy:* “Plutos is up to date.”; “Version 0.6.0 is ready. It goes in when you quit Plutos.”; “Homebrew updates this copy. Run brew upgrade.”; “The download didn't pass its checks, so I threw it away.”; “I can't change Plutos where it is. Drag it to Applications first.”; the switch “Get updates by itself” (on).

- [ ] **Step 1: Failing tests:** `only_newer_full_releases_with_a_dmg`; `a_cask_install_never_downloads`; `each_failed_check_throws_the_download_away` (signature, notarization, bundle id, version, shorter than promised); `never_goes_back_to_an_older_version`; `the_swap_is_all_or_nothing` (a failure at each step leaves a working app at the old place); `a_new_app_that_wont_start_is_swapped_back`; `not_writable_says_so`; `nothing_is_sent_but_the_request`: no name, id or count in the headers.
- [ ] **Step 2:** `MAC -p plutos-mac --test updates`. Expected: fails. **Step 3:** Implement with pretend `Checks` and real folders. **Step 4:** Run. Expected: pass. Commit. **Step 5: BLOCKED ON FOUNDER (needs Task 20, Step 5):** the same with two signed versions, by hand.

### Task 22: Release, cask and website

**Files:**
- Create: `core/packaging/brew/{bump-cask.sh,bump-cask-test.sh}`, `testdata/plutos-*.rb`
- Modify: `.github/workflows/release.yml` (a job that builds and adds the `.dmg`; `bump-tap` also writes `Casks/plutos.rb`), `workflow-test.sh`, `README.md`, the website's download page (its own repository)

- [ ] **Step 1: Failing test** `bump-cask-test.sh`: from a version and a checksum file it writes exactly the expected cask: `depends_on macos: ">= :sonoma"`, `app "Plutos.app"`, `uninstall quit: "org.plutos.mac"`, `zap trash:` only the app's own folders (the shared `pikko` folders are left for the `pikko` formula). No `auto_updates`. Nothing is written when the checksum is missing.
- [ ] **Step 2:** Run. Expected: fails. **Step 3:** Implement. The release job uses Task 20's scripts and environment. Without the certificate the rest of the release still goes out and the Mac app is left out, with a notice. Run the test. Expected: pass. Commit.
- [ ] **Step 4: BLOCKED ON FOUNDER:** his yes to publish, with the exact release, tap change and website change shown first.

### Task 23: By hand, before the first release (BLOCKED ON FOUNDER)

**Files:** Create: `mac/HAND-TEST.md` (this list, with a box and a date each).

On the founder's Mac, with the signed app from Task 20, practice folder first (`mac/dev.sh run`):

- [ ] The hotkey over a full-screen video and a full-screen browser: the bar is on top and takes typing; Esc gives the keyboard back to that app.
- [ ] Two screens: it opens on the one being typed in. Then with one unplugged.
- [ ] VoiceOver only, screen off: find, tidy, undo.
- [ ] A clean macOS account: from the `.dmg` to a tidy Downloads folder without the terminal, an account or AI. Say no to one folder, and follow the button to System Settings. If its page (`x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension?Privacy_FilesAndFolders`) opens only Privacy & Security on this macOS, the words must still be right.
- [ ] Replacing a Homebrew install that has a key, history and a running service: the app explains, stops it when told, and the old history and settings are there. Note whether macOS asks about the key, how often, and that “Always Allow” ends it.
- [ ] `pikko status`, `pikko history` and `pikko undo` from Homebrew's 0.4.0, against the app's agentd.
- [ ] Copy, paste and select all in the bar; Tamil and emoji typing; Reduce Motion; Increase Contrast.
- [ ] Desktop and Documents kept in iCloud, with files that aren't downloaded: tidying doesn't download them.
- [ ] Only then: tidy the real Downloads, look, Undo, look again.
