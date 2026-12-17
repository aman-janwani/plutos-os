# Plutos Browser Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Plutos's own web browser on Ubuntu's WebKitGTK, with tabs, history, downloads, private windows and saved passwords, where the assistant reads and uses allowed sites through PAP, under the same per-site rights and "asks first" rules as every other app.

**Architecture:**
- A new program, `pikko-browser` (`desktop/apps/browser`), on `web-host`, like the Camera. Its buttons are a Plutos web app (`desktop/ui/src/apps/browser/`) in a `pikko://` view. Each tab is a native WebKit view placed beside it, in a web context and lasting session of its own.
- Tabs, history, bookmarks, downloads, sleep, sites and the Firefox hand-off live in a pure crate, `pikko-browser-core` (`desktop/apps/browser-core`), so they test without a display and a Mac port later is mostly a new view layer.
- For PAP the browser is the provider of its own windows over `plutos_agent_v1`: one `PapSurface` and one `WaylandCarrier` per window. Source 0 is the chrome. The front tab of an allowed site gets `pap-web` with the outside rules (Task 44e), injected in the `plutos-pap` script world. The browser stamps each tab's site from its own view, never from the page. `pikko-input-helper` stays the gate, and agentd stays the judge.

**Tech Stack:**
- Rust 1.93, edition 2024; `webkit6` 0.6 (webkitgtk-6.0 2.52 from Ubuntu, never patched), `gtk4` 0.11 (`v4_22`), `gdk4-wayland` 0.11, `gstreamer` 0.25 (codec check), `rusqlite` 0.32 `bundled` (as `photos-core`), `secret-service` ~6.0 (as `pikko-agent`), `url` 2.
- TypeScript, Preact and Playwright in `desktop/ui`; Mozilla's Readability (Apache-2.0), vendored.
- pikko-labwc patch 0012 (`plutos_agent_v1`), `pikko-input-helper`, `pikko-agent`, `pikko-ipc`, `pap-tree`, `pap-schema`, as on `pap-stage3`.
- Check every new crate's version on crates.io when its task starts, and pin it with `~` like the rest of `desktop/`.

**Spec:** `docs/design/2026-12-17-plutos-browser-design.md` (approved by the founder on 17 December 2026 with D1-D7 and the change to Task 44). It keeps the trust rules of `docs/design/2026-12-17-pap-for-web-apps.md` sections 6.1-6.7 (branch `pap-web-outside`), and builds on the PAP spec and plan (`docs/design/2026-12-15-plutos-agent-protocol.md`, `docs/superpowers/plans/2026-12-15-plutos-agent-protocol.md`, branch `pap-stage3`). Section names below are the browser design's unless another document is named.

## Order of work and what waits for PAP

| Task | Needs | Can start |
|---|---|---|
| 45a Sandbox check | nothing | **now**, from `origin/main` |
| 45b Window, chrome, one page | 45a | **now** (after 45a) |
| 45c Tabs, address bar, history, restore | 45b | **now** (after 45b) |
| 45d Bookmarks, downloads, zoom, find, print, reader, site permissions | 45b | **now** (after 45b) |
| 45e Private windows and trackers | 45b | **now** (after 45b) |
| 45f Tab sleep and memory | 45c | **now** (after 45c) |
| 45i Saved passwords (D1 B) | 45b, 45e | **now** (after 45e) |
| 45j Open in Firefox | 45b | **now** (after 45b) |
| 45g Chrome and pages as PAP sources | 45c; PAP Tasks 23 (done on `pap-stage3`), 26 (`pap-t26`, in progress), 44a (after Task 25), 44e (after Task 26) | waits |
| 45h Sites: the `sites` event and the helper's site gate | 45g; PAP Task 24 (done), 44a | waits |
| 45m Browser verbs, `browser.open` rules, the send net, spend at the computer | 45h; PAP 44f | waits |
| 45k Conformance, 50 sites, numbers (replaces 44g, 44h) | 45m, 45d, 45j; PAP Task 26 | waits |
| 45l Into the image | 45k (D2's result), the founder's yes on the tracker list (D5) | waits |

- **Branch.** `plutos-browser`, from `origin/main`, in a fresh worktree (`~/code/pikko-browser`). Tasks 45a-45f, 45i and 45j need nothing from PAP.
- **Before 45g** the branch merges `origin/pap-stage3` once that branch holds Tasks 25, 26, 44a and 44e (or `origin/main` once stage 3 has merged there). 44a and 44e live in the PAP plan's Stage 9; they are not repeated here.
- **45h is split from the design's 45h.** The sites event and the site gate are 45h; the verbs, the send net and the spend rule are a new 45m, so a reviewer can pass one without the other. 45i and 45j start earlier than the design said: neither needs PAP, and their PAP tests move to 45m.
- Until PAP Task 36 lands, send, delete and spend on a website are handed to the person (45m pins it).

## Engineering calls made in this plan (mine)

Each is decided here so the tasks agree. A reviewer may question any of them.

- **Where the code lives.** `desktop/apps/browser` (crate and binary `pikko-browser`) and `desktop/apps/browser-core` (crate `pikko-browser-core`), the same shape as `desktop/apps/camera` and `camera-core`. The design's `desktop/web-browser` and `desktop/browser-core` names are not used. `desktop/browser/` stays the Firefox add-on's folder.
- **Which package ships it.** `pikko-apps` (like `pikko-camera`). The `pikko-browser` .deb keeps its old job (Firefox theme, add-on, policies). Renaming that package is out of scope.
- **Private windows run in the same process, never with a scene.** The compositor names an app by its process's cgroup scope, so a window can't get its own rights there. The private window's toplevel gets the app id `org.pikkoos.Browser.Private` (`gdk4_wayland::WaylandToplevel::set_application_id`); the helper hides it whole by that id (NeverShow); and the browser never creates a `WaylandCarrier` for it, so no ring exists to hand over.
- **The fill choice for saved passwords is its own small window** with the toplevel app id `org.pikkoos.Browser.Fill`, on the NeverShow list. The helper already refuses any action whose target is a NeverShow window, so a click from the screenshot loop can't fill. There is no verb for it.
- **The `sites` event is chunked.** A Wayland message is at most 4,096 bytes, and a person can allow hundreds of sites. Version 2 adds `plutos_agent_admin_v1.set_sites(string app_id, array chunk, uint flags)` and `plutos_agent_scene_v1.sites(array chunk, uint flags)`. `chunk` is NUL-separated ASCII origins, at most 3,072 bytes; flag bit 0 is first, bit 1 is last. A browser applies a list only when its last chunk arrives.
- **The browser learns how far a step was approved** from a new optional field, `Invoke.approved_risk = 8` (`Risk`), set only by the helper from agentd's verdict and stripped from anything else. A provider that sees none treats the step as `read`. The send net (45m) needs it.
- **Who may set a node's site.** 44a says the helper sets it for documents read through the bridge. For Plutos Browser the browser stamps it (section 2.1). The helper keeps `Node.site` only in frames from scenes of `org.pikkoos.Browser`, and drops it from any other provider's frames.
- **Two kinds of origin.** `pikko_browser_core::Origin` (http and https, any port) keys zoom, site permissions and saved passwords. PAP rights use `pap_tree::Site` (Task 44a: https and localhost only).
- **Reader view's output** loads into the tab's own web view (`load_alternate_html`, scripts off for that load), never into a `pikko://` view.
- **The chrome talks to the browser** through the app bridge: `AppId::Browser` (`org.pikkoos.Browser`), its own `browser` namespace, and `AppCall::Browser*` calls. The host sends one event, `browser_state`.
- **Search (D4).** The engines are a fixed list in `browser-core/src/search.rs`. DuckDuckGo is preselected as the non-tracking engine; the founder can change the constant. Nothing is fetched while typing.

## Global Constraints

Copied from the design (and the web apps design where named). Every task's requirements include this section.

- **Engine:** "WebKitGTK from Ubuntu's packages, never patched." Never: "Patch, fork or build WebKit ourselves. Ubuntu's fixes must reach people unchanged."
- **Sandbox:** never "Turn the sandbox off, or ship the browser as a Flatpak or Snap." "No sandbox, no web pages": at start the browser removes the disable-sandbox and inspector variables, checks its first web process "for its own pid namespace and `Seccomp: 2`", and otherwise shows "This computer can't run web pages safely" and offers Firefox.
- **Release builds:** never "Ship the remote inspector, WebDriver or automation in a release build. They exist only in test-hooks builds." Never "Ignore certificate errors, or let file pages reach other files or the web." Never "Run our scripts in the page's own world, or load browser code from the network." Never "Share a context or session between the chrome and the web."
- **Words on a page are data** (web design 6.2, "Words on a page are never orders"): "Every name, value and message from a page reaches the model fenced as untrusted, with the site's name on the fence." "Only visible text is read, it is fenced, and the session is marked." "Typing is sending."
- **The site comes from the browser, never from the page:** "The browser stamps it on the `Document` node from the view's own address, using `Site::from_url` (Task 44a). Any frame that names a site is refused."
- **Never readable:**
  - private windows: "Nothing is stored, and the assistant can never see them"; "no PAP source is ever made in them";
  - password and card fields: "Password and one-time code fields are secure nodes. Their value is never sent, and `set_value` on them is refused. Card fields follow Task 44e.";
  - file paths: "Chosen files | The file's name, never its path." (web design 6.5);
  - cookies and storage: "Cookies, page storage, scripts, the page's source | Never collected. No field for them exists." (web design 6.5);
  - "What has no verb at all: filling or reading a password, opening a private window, and changing a site's rights."
- **Send, delete and spend always ask:** "Send, delete and spend are judged as in Task 44f. The page's risk word can only raise the risk, a submit button counts as send, and typing asks." Until Task 36, they are handed to the person.
- **Spend:** "Send and delete can be approved on the phone. Spend on a website only at the computer in v1" (D6).
- **Rights per exact site:** "Rights stay per exact site, with Task 44a's store, question and Settings page. Two locks apply: the browser's own rights, then the site's." "A site is an exact origin: `https://mail.example.com` is not `https://example.com`." (web design 6.1). "The helper stays the gate. It drops a document without `see` and refuses invokes without `act`, whatever the browser sends."
- **No accounts or telemetry** (founder rule). From the design: "Suggestions come from your own history and bookmarks only, so nothing is sent while you type." "The list ships with the browser and is never fetched." Open in Firefox: "Only the address goes. Never cookies, form contents, history or sign-ins." No sync and no sign-in to Plutos in v1.
- **8 GB laptops:** "Target: with 5 awake tabs, the browser uses under 1.5 GB of PSS." Tabs sleep "after 10 minutes in the background; oldest first, when memory runs low (`/proc/pressure/memory`, or under 15% available); beyond 6 awake tabs on 8 GB." Never asleep: "a tab playing sound; the assistant's working tab; a page that asks before closing".
- **Firefox stays installed** for sites that need it. The person's default browser stays Firefox until the 50-site check passes 45 of 50 (D2).
- **Words:** plain, short, sentence case. The exact copy a task fixes is in that task.
- **Repo rules:** no assistant vendor name in tracked files under `core/`, `desktop/`, `os/` or `.github/`, or in any commit message; run `core/docker/no-attribution.sh "origin/main..HEAD"` before every push; no `Co-Authored-By` trailer; never `--no-verify`; never force-push another person's branch.
- **Where tests run:** every build and test runs on the founder's Ubuntu PC (`tools/remote-test.sh --runner pikko-box`) or, when the PC already has a run waiting, on GitHub's runners. Never on the Mac: no `cargo`, `npm` or `docker` there. The Mac only edits, commits and pushes.

### Commands used below

- `BOX '<cmd>'`: `tools/remote-test.sh --runner pikko-box --label <task> -- '<cmd>'`. It runs what is pushed, so before each Run step: `git commit -m "<task>: <what> (wip)"` and `git push`. The task's last commit carries its real message.
- `GH '<cmd>'`: the same without `--runner` (GitHub's hosted runners). Use it only when the PC has a run waiting.
- Inside the quotes:
  - `DESK <crate> [filter]`: `desktop/docker/rig-run.sh cargo test --manifest-path desktop/Cargo.toml -p <crate> [filter]`;
  - `CORE <crate> [filter]`: the same against `core/Cargo.toml`;
  - `CC <name>`: `desktop/docker/rig-run.sh desktop/docker/cc-tests/run.sh <name>` (test file `desktop/docker/cc-tests/t_<name>.sh`, a live pikko-labwc session);
  - `UI <spec>`: `desktop/docker/ui-run.sh npx playwright test tests/<spec>`;
  - `LABWC`: `os/pikko-labwc/build-run.sh --test-hooks` (before any `CC` test that uses a new patch);
  - `IMG <name>`: `os/docker/os-run.sh --privileged --both os/docker/image-tests/t_<name>.sh`;
  - `PKG`: `docker build -f desktop/docker/apps-package.Dockerfile -t pikko-apps-pkg . && docker run --rm pikko-apps-pkg`.
- On the PC, `remote-test.yml` already runs the rig under the `pikko-rig` AppArmor profile, so WebKit's sandbox is on in every rig test.

## Review Focus

1. **A hostile page.** It hides orders in its text, poses as another site, lies about its buttons, and tries to send data during a step that was approved only to change something, including by moving the tab to `https://attacker.example/?q=<secret>`. Expected: nothing passes the gates. The helper drops what it should, agentd asks, and the send net stops the post or the cross-site navigation with "The page tried to send something; I stopped it." Tests: 45k `hostile_page_gets_nothing_past_the_gates`; 45m `navigation_to_another_site_during_a_change_step_stopped`; 45g `page_cannot_see_pap_world`, `frame_naming_a_site_refused`.
2. **A page that changes after the yes.** The button is renamed, the form's address changes, or the tab moves to another site between the judging and the press. Expected: nothing happens on a different site or a different button, and the step says it looked again. Tests: 45g cc `old_ids_refused_after_navigation`; 45m `invoke_after_the_tab_changed_site_is_refused`; 45k runs 44e's `renamed_after_approval_is_refused` and `form_address_changed_after_approval_is_refused` through the browser.
3. **A site that refuses WebKitGTK** (it says "browser not supported", or plays nothing). Expected: the page shows as the site sends it, Open in Firefox is one click away, the known-sites bar offers it, and the assistant offers the same button and goes on in Firefox through the bridge under the same site rights. Tests: 45b `user_agent_is_webkits_own`; 45j `known_drm_site_shows_bar`, `menu_runs_firefox_with_the_address`; 45m `open_in_firefox_from_the_assistant_hands_only_the_address`; the 50-site run in 45k counts these sites.
4. **Memory on an 8 GB laptop** with 8 to 10 tabs, one of them a heavy web app. Expected: at most 6 tabs awake, the browser under 1.5 GB PSS with 5 busy tabs, no typed text lost, and a runaway tab stopped with a Reload button, never the laptop swapping. Tests: 45f `oldest_sleeps_first`, `asks_before_close_stays_awake`, cc `browser_mem_stays_under_budget` (8 GB container), `runaway_tab_stopped`.
5. **The sandbox under Ubuntu 26.04's AppArmor.** The user-namespace limit could stop bubblewrap on a real install, even though the rig works. Expected: on the installed image `pikko-browser --doctor` says the sandbox is on; if it can't be, pages never load and Firefox is offered. Tests: 45a `no_sandbox_refuses_pages`, cc `doctor_reports_sandbox_on`; 45b cc `refusal_screen_when_sandbox_off`; 45l `IMG browser_sandbox` (boots the real image and runs `--doctor` as the live user).

---

### Task 45a: Sandbox check, `pikko-browser --doctor`

**Files:**
- Modify: `desktop/Cargo.toml` (member `apps/browser`).
- Create: `desktop/apps/browser/{Cargo.toml,build.rs,src/main.rs,src/lib.rs,src/env.rs,src/doctor.rs}`. `build.rs` embeds `dist/apps/browser` as the Camera's does (the page arrives in 45b).
- Modify: `desktop/app-host/Cargo.toml` deb assets: `["target/release/pikko-browser", "usr/bin/", "755"]`, with no desktop entry yet, so the founder can run `--doctor` from CI's `.deb`. `desktop/docker/apps-package.Dockerfile` builds `-p pikko-browser`.
- Test: `desktop/apps/browser/tests/doctor.rs` (pure, fixture `/proc` trees under `tests/fixtures/proc-*`), `desktop/docker/cc-tests/t_browser_doctor.sh`.

**Interfaces:**
- Produces:
  - `pub const SANDBOX_VARIABLES: [&str; 1] = ["WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS"]`. `pub unsafe fn scrub_env()` removes these and `pikko_web_host::view::INSPECTOR_VARIABLES` (test-hooks builds keep the inspector ones). `main` calls it first, before any thread.
  - `pub struct SandboxReport { pub web_process: Option<u32>, pub own_pid_namespace: bool, pub seccomp: Option<u8> }` with `pub fn safe(&self) -> bool` (true only for an own pid namespace and `seccomp == Some(2)`).
  - `pub fn probe(browser_pid: u32, proc_root: &Path) -> SandboxReport`: finds a `WebKitWebProcess` whose ancestor is `browser_pid` (bubblewrap sits between them), compares `ns/pid` links, and reads `Seccomp:` from its `status`.
  - `pub struct Doctor { pub webkit: (u32, u32, u32), pub sandbox: SandboxReport, pub features: Vec<(String, bool)>, pub codecs: Vec<(String, bool)> }`; `pub fn run_doctor() -> Doctor` (loads `about:blank` in a hidden view, waits for its web process, probes); `pub fn render(&Doctor, json: bool) -> String`. Features: WebKit's feature list entries for WebRTC, encrypted media, WebGPU and site isolation. Codecs: GStreamer factories `avdec_h264`, `avdec_aac`, `vp9dec` or `vpxdec`, `opusdec`.
  - CLI: `pikko-browser --doctor [--json]`, exit 0 when the sandbox is on, 3 when it is off.

- [ ] **Step 1: Failing tests:** `sandbox_on_means_own_pid_namespace_and_seccomp`, `seccomp_1_or_missing_is_not_safe`, `same_pid_namespace_is_not_safe`, `probe_finds_web_process_below_bwrap`, `no_web_process_is_not_safe`, `disable_variable_is_removed`, `inspector_variables_are_removed_without_test_hooks`, `no_sandbox_refuses_pages` (`PageGate::from(&SandboxReport)` is `Refuse` unless `safe()`), `doctor_json_has_version_sandbox_features_codecs`; cc `doctor_reports_sandbox_on` (exit 0, `"sandbox":"on"`) and `doctor_names_missing_h264` (the rig has no `gstreamer1.0-libav`, so `avdec_h264` is false).
- [ ] **Step 2: Run:** `BOX 'DESK pikko-browser doctor && CC browser_doctor'`. Expected: FAIL.
- [ ] **Step 3: Implement** `env.rs` and `doctor.rs`, and `pub enum PageGate { Allow, Refuse }` in `lib.rs`.
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: The real laptop (founder present).** Ask the controller to have the founder install the branch's CI `pikko-apps` .deb on the 8 GB reference laptop (Ubuntu 26.04 defaults) and run `pikko-browser --doctor`. Write the output into the commit message. If the sandbox is off because of the user-namespace limit, write `os/packaging/pikko-system/apparmor.d/pikko-browser-bwrap`: a profile that gives only `/usr/bin/bwrap` started by `pikko-browser` the `userns` permission, as Ubuntu advises; never lift the limit for the whole system. Show it to the founder and ship it only on his yes. 45l's image test checks it either way.
- [ ] **Step 6: Commit:** "Plutos Browser: the sandbox check and --doctor".

### Task 45b: Window, chrome, one page

**Files:**
- Modify: `desktop/Cargo.toml` (member `apps/browser-core`).
- Create: `desktop/apps/browser-core/{Cargo.toml,src/lib.rs,src/origin.rs}` (pure: no GTK, builds on every platform).
- Create: `desktop/apps/browser/src/{views.rs,window.rs,area.rs,bridge.rs,errors.rs}`.
- Modify: `desktop/app-bridge/src/call.rs` (`AppId::Browser`, the `browser` namespace, `AppCall::Browser*`); create `desktop/app-bridge/src/browser.rs` (ts-rs types into `desktop/ui/src/gen/`).
- Create: `desktop/ui/src/apps/browser/{index.tsx,Chrome.tsx,AddressBar.tsx,Refused.tsx,browser.css}`.
- Create: `desktop/apps/data/org.pikkoos.Browser.desktop` (installed in 45l) and `desktop/ui/src/lib/appicons/org.pikkoos.Browser.svg`.
- Test: `desktop/apps/browser/tests/webkit.rs` (`harness = false`, a GTK main of its own, as `web-host`'s), `desktop/ui/tests/browser-chrome.spec.ts`, `desktop/docker/cc-tests/t_browser_window.sh`, `desktop/apps/browser-core/tests/origin.rs`.

**Interfaces:**
- Produces:
  - `pub struct Origin { scheme: String, host: String, port: Option<u16> }`; `Origin::from_url(&str) -> Option<Origin>` (http and https only; ASCII host, IDN in its `xn--` form; default ports dropped); `Display` gives `https://host[:port]`.
  - `pub struct Profile { pub data: PathBuf, pub cache: PathBuf }`; `Profile::default_dirs() -> Profile` = `~/.local/share/pikko/browser`, `~/.cache/pikko/browser`.
  - `pub struct PageViews`; `PageViews::new(profile: &Profile) -> PageViews` makes a `WebContext` of its own (never the chrome's) and a lasting `NetworkSession::new(data, cache)` with `TLSErrorsPolicy::Fail` and `set_automation_allowed(false)`; `PageViews::create(&self) -> WebView`. No `pikko://` scheme is registered on it.
  - `pub fn web_settings() -> webkit6::Settings`: scripts on; developer extras off (on with test-hooks); `allow_file_access_from_file_urls` and `allow_universal_access_from_file_urls` off; `javascript_can_open_windows_automatically` off; site-specific quirks on; WebGL on; hardware acceleration from `web_host::view::acceleration_policy`. The user agent is left as WebKit's own.
  - The chrome is a `web_host::view::ShellViews` view at `pikko://app/browser/`. `area.rs`: `pub struct PageArea` keeps the front tab's view at the rectangle the chrome reports (`web_host::slots::clamp`).
  - `AppCall`: `BrowserReady`, `BrowserNavigate { input: String }`, `BrowserBack`, `BrowserForward`, `BrowserReload`, `BrowserStop`, `BrowserPageArea { rect: Rect }`. Event `browser_state`: `BrowserState { tabs: Vec<TabView>, front: u32, refused: bool }`, `TabView { id: u32, title: String, url: String, loading: bool, security: Security, can_back: bool, can_forward: bool }`, `enum Security { Secure, NotSecure, Error }`.
  - `errors.rs`: `pub fn error_page(kind: LoadError, url: &str) -> String`, static HTML with no script and no button that continues. Copy: TLS: "This site's security certificate isn't valid, so Plutos Browser won't open it." Refused: "This computer can't run web pages safely." with the button "Open Firefox".
  - Until 45c, `BrowserNavigate` opens only a full `http(s)://` address.

- [ ] **Step 1: Failing tests:** `origin_is_scheme_host_and_unusual_port`, `idn_host_is_shown_as_xn`, `file_and_data_have_no_origin`; GTK `pages_never_share_the_chrome_context` (different `WebContext` and `NetworkSession` pointers), `page_cannot_load_pikko_scheme`, `inspector_and_automation_off`, `file_page_cannot_read_other_files`, `user_agent_is_webkits_own` (no `Plutos` token); cc `page_loads_in_the_page_area` (a local http page's title reaches `browser_state`), `tls_error_has_no_continue` (a self-signed local https server: the error page, no link or button but "Back"), `refusal_screen_when_sandbox_off` (test-hooks `PIKKO_BROWSER_TEST_SANDBOX=off`: no page view exists, the chrome shows the refusal); `UI browser-chrome.spec.ts`: address bar, back, forward, reload, the lock icon per `Security`, the refusal screen.
- [ ] **Step 2: Run:** `BOX 'DESK pikko-browser-core && DESK pikko-browser --test webkit && CC browser_window && UI browser-chrome.spec.ts'`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Commit:** "Plutos Browser: a window, its chrome and one page".

### Task 45c: Tabs, address bar, history, restore after a crash or an update

**Files:**
- Create: `desktop/apps/browser-core/src/{tabs.rs,history.rs,bookmarks.rs,omnibox.rs,search.rs,session.rs,update.rs}`.
- Create: `desktop/apps/browser/src/{tabs.rs,restore.rs}`; modify `window.rs`, `bridge.rs`.
- Create: `desktop/ui/src/apps/browser/{Tabs.tsx,Suggestions.tsx,FirstRun.tsx,RestartBar.tsx}`.
- Test: `desktop/apps/browser-core/tests/{tabs,history,bookmarks,omnibox,session,update}.rs`, `desktop/docker/cc-tests/t_browser_tabs.sh`, `desktop/ui/tests/browser-tabs.spec.ts`.

**Interfaces:**
- Produces:
  - `pub struct TabId(u32)`; `pub struct Tabs`: `open(url, after: Option<TabId>) -> TabId`, `close(TabId) -> Option<ClosedTab>`, `reopen() -> Option<TabId>` (the last 10 closed), `switch(TabId)`, `move_to(TabId, usize)`, `front() -> TabId`, `list() -> &[TabState]`.
  - `pub struct History`: `open(path: &Path) -> rusqlite::Result<History>` (`<profile>/history.sqlite`), `visit(url: &str, title: &str, at_unix_ms: i64)`, `matches(text: &str, limit: usize) -> Vec<Visit>`, `clear()`.
  - `pub struct Bookmarks` (`<profile>/bookmarks.sqlite`): `add(url, title) -> BookmarkId`, `remove(BookmarkId)`, `list() -> Vec<Bookmark>`, `matches(text, limit)`. Its menu and star arrive in 45d.
  - `pub enum Input { Address(String), Words(String) }`; `pub fn classify(text: &str) -> Input`. `pub struct Omnibox<'a> { history: &'a History, bookmarks: &'a Bookmarks }`; `Omnibox::suggest(&self, text: &str) -> Vec<Suggestion>`; `pub enum Suggestion { Open { url: String, title: String }, Search { words: String } }`. It has no network path.
  - `pub struct SearchEngine { pub id: &'static str, pub name: &'static str, pub url: &'static str /* with {words} */ }`; `pub const ENGINES: &[SearchEngine]`; `pub const DEFAULT_ENGINE: &str = "duckduckgo"`; `pub fn search_url(engine: &SearchEngine, words: &str) -> String`.
  - `pub struct SessionFile`: `save(path, &SavedSession) -> io::Result<()>` (temp file and rename, on every tab change), `load(path) -> Option<SavedSession>`; `SavedSession { tabs: Vec<SavedTab>, front: usize }`, `SavedTab { url: String, title: String, state: Vec<u8> /* WebView::session_state serialized */ }`.
  - `pub struct UpdateWatch`: `UpdateWatch::new(library: PathBuf)` (the path of `libwebkitgtk-6.0.so` from `/proc/self/maps`); `changed(&self, now: (u64, u64) /* dev, inode */) -> bool`. `pub fn may_restart(idle_ms: u64, tabs: &[TabState]) -> bool`: idle 10 minutes, no tab playing sound, no page that asks before closing.
  - `AppCall`: `BrowserTab { op: TabOp }` (`New`, `Close { id }`, `Switch { id }`, `Move { id, to }`, `Reopen`), `BrowserSuggest { text }` (answers `Vec<Suggestion>`), `BrowserFirstRun { engine: String }`, `BrowserRestart`.
  - A page's `create` signal (a link with a target) opens a new tab after the opener's tab, never a new window.
  - Copy: first run: "Which search engine should Plutos Browser use?" (DuckDuckGo first and selected); update bar: "Restart to finish an update" with the button "Restart".

- [ ] **Step 1: Failing tests:** `words_search_addresses_open` (`"plutos os"` → Words; `"example.com"` → `https://example.com/`; `"localhost:8080"` → `http://localhost:8080/`; `"a.b c"` → Words; `"javascript:alert(1)"` → Words), `suggestions_come_from_history_and_bookmarks_only`, `bookmark_add_list_remove`, `clear_history_clears_all` (visits, suggestions, closed tabs and the saved back lists), `closed_tab_reopens_with_its_history`, `session_file_is_written_atomically`, `update_is_seen_by_inode`, `restart_waits_for_idle_sound_and_asks_before_close`; cc `crash_restores_tabs` (three tabs, `kill -9`, start again: same tabs, front and back lists), `suggestions_never_leave_the_computer` (test-hooks proxy on the page session counts requests while ten letters are typed: 0), `link_with_target_opens_a_tab_not_a_window`, `library_change_shows_restart_bar`; `UI browser-tabs.spec.ts`: tab strip, suggestions, first-run choice.
- [ ] **Step 2: Run:** `BOX 'DESK pikko-browser-core && CC browser_tabs && UI browser-tabs.spec.ts'`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Commit:** "Plutos Browser: tabs, the address bar, history and restore".

### Task 45d: Bookmarks, downloads, zoom, find, print, reader view, site permissions

**Files:**
- Create: `desktop/apps/browser-core/src/{downloads.rs,zoom.rs,permissions.rs}` (bookmarks' store is 45c's).
- Create: `desktop/apps/browser/src/{downloads.rs,print.rs,reader.rs,find.rs,permissions.rs,popover.rs}`.
- Create: `desktop/apps/browser/data/readability/{Readability.js,LICENSE}` (Mozilla's, Apache-2.0, a pinned release); add it to `core/packaging/THIRD-PARTY-NOTICES.txt` with `tools/third-party-notices.sh`.
- Create: `desktop/ui/src/apps/browser/{Menu.tsx,Downloads.tsx,Bookmarks.tsx,FindBar.tsx,PermissionBar.tsx}` and the popover page `desktop/ui/src/apps/browser/popover/index.tsx` (add `browser/popover` to `subpages` in `desktop/ui/build.mjs`).
- Test: `desktop/apps/browser-core/tests/{downloads,zoom,permissions}.rs`, `desktop/docker/cc-tests/t_browser_tools.sh`, `desktop/ui/tests/browser-menu.spec.ts`.

**Interfaces:**
- Produces:
  - `pub struct Downloads`: `start(suggested_name: &str, dir: &Path) -> PathBuf` (a free name in `~/Downloads`, written as `<name>.part` until finished), `finish(id)`, `fail(id)`, `list() -> Vec<DownloadView>`. Only the file name reaches the chrome, never the path.
  - `pub struct ZoomStore`: `get(&Origin) -> f64`, `set(&Origin, f64)` (0.3 to 3.0), kept in `<profile>/sites.sqlite`.
  - `pub enum Permission { Location, Notifications, Camera, Microphone }`; `pub struct Permissions`: `get(&Origin, Permission) -> Option<bool>`, `set(&Origin, Permission, bool)`, in `sites.sqlite`.
  - PDF: a main-frame response of `application/pdf` is downloaded, then opened in Plutos's Viewer (`pikko-app viewer <file>` through GIO's handler for the type).
  - Reader: Readability runs in the script world `plutos-reader`; its article loads into the same tab with `load_alternate_html`, scripts off for that load and back on with the next navigation. `print.rs` uses `webkit6::PrintOperation`. `find.rs` uses `FindController`.
  - Menus over the page open in a small chrome-context view (`popover.rs`), never in the page.
  - `AppCall`: `BrowserMenu { item: MenuItem }`, `BrowserBookmark { op: BookmarkOp }`, `BrowserDownloads { op: DownloadOp }`, `BrowserFind { text: String, backwards: bool }`, `BrowserZoom { level: f64 }`, `BrowserPermission { allow: bool, remember: bool }`.
  - Copy: "<site> wants to know your location." / "use your camera" / "use your microphone" / "show notifications", with "Allow" and "Don't allow" and the check box "Remember for this site".

- [ ] **Step 1: Failing tests:** `download_name_is_free_and_part_until_done`, `download_view_has_no_path`, `zoom_kept_per_site`, `zoom_is_clamped`, `permission_remembered_per_origin_not_per_host`; cc `download_lists_in_downloads`, `pdf_opens_in_viewer`, `reader_runs_in_its_own_world` (the page's scripts see no Readability globals), `reader_never_loads_in_the_chrome_context`, `reader_page_runs_no_script`, `find_highlights_and_counts`, `location_asks_then_remembers`, `menu_over_the_page_is_not_in_the_page`; `UI browser-menu.spec.ts`.
- [ ] **Step 2: Run:** `BOX 'DESK pikko-browser-core && CC browser_tools && UI browser-menu.spec.ts'`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Commit:** "Plutos Browser: bookmarks, downloads, zoom, find, print, reader view and site permissions".

### Task 45e: Private windows and tracker blocking

**Files:**
- Create: `desktop/apps/browser/src/{private.rs,filters.rs}`, `desktop/apps/browser-core/src/filters.rs`.
- Create: `desktop/apps/browser/data/filters/test-trackers.json` (a small list for tests; the shipped list waits for the founder, Step 5).
- Modify: `core/pikko-agent/src/computer/rules.rs`: `NeverShow::default().bundle_ids` gains `org.pikkoos.Browser.Private` and `org.pikkoos.Browser.Fill`.
- Test: `desktop/apps/browser-core/tests/filters.rs`, `core/pikko-agent/tests/` (the NeverShow case beside the existing rules tests), `desktop/docker/cc-tests/t_browser_private.sh`.

**Interfaces:**
- Produces:
  - `pub const PRIVATE_APP_ID: &str = "org.pikkoos.Browser.Private"`; `pub fn open_private_window(app: &gtk4::Application) -> gtk4::ApplicationWindow`: its own `NetworkSession::new_ephemeral()` and `PageViews` context, history, session file and downloads list off; its toplevel's app id set to `PRIVATE_APP_ID` before it is mapped; no `WaylandCarrier` is ever made for it (45g checks that with a test).
  - `pub fn validate_filter(json: &str) -> Result<usize, FilterError>` (the content-blocker JSON shape, the rule count). `filters.rs` (browser): compiles with `UserContentFilterStore` in `<cache>/filters/` and adds it to every page's content manager; `NetworkSession::set_itp_enabled(true)` on the lasting session.
  - `AppCall::BrowserMenu { item: MenuItem::NewPrivateWindow }`. Private windows are dark-themed with "Private" in the chrome, and nothing of theirs reaches `history.sqlite`, `bookmarks` suggestions or `session.json`.

- [ ] **Step 1: Failing tests:** `filter_json_is_validated`, `bad_filter_is_refused_not_half_applied`, `never_show_lists_private_and_fill_windows`; cc `private_writes_nothing_to_disk` (a visit in a private window: the profile folder's files are byte-identical before and after, and its cookies are gone after close), `private_has_own_app_id`, `private_hidden_whole_in_tamil` (the page's title is Tamil, and `pikko pap dump` and the screenshot path's elements show one hidden window with no title), `tracker_list_compiles_and_blocks` (a local page that loads a listed tracker host: the request never reaches the local server), `itp_is_on`.
- [ ] **Step 2: Run:** `BOX 'DESK pikko-browser-core filters && CORE pikko-agent rules && CC browser_private'`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: The tracker list (D5).** Check the licences of the candidate lists and whether each may be shipped in a free package. Write a short table (list, licence, may ship, size) into the commit message, and ask the controller to put it to the founder. Ship nothing but the test list until he says yes; 45l adds his pick.
- [ ] **Step 6: Commit:** "Plutos Browser: private windows and tracker blocking".

### Task 45f: Tab sleep and memory

**Files:**
- Create: `desktop/apps/browser-core/src/sleep.rs`, `desktop/apps/browser/src/sleep.rs`.
- Modify: `desktop/shell-core/src/mem.rs`: a "Browser" group (`pikko-browser`, and `WebKitWebProcess` / `WebKitNetworkProcess` whose ancestor is `pikko-browser`), so `pikko-mem` counts it apart.
- Create: `desktop/docker/web-pages/heavy/` (local pages that hold 100 to 300 MB each, one that grows without end, one with a `beforeunload` handler, one playing sound).
- Test: `desktop/apps/browser-core/tests/sleep.rs`, `desktop/shell-core/tests/mem.rs` (new case), `desktop/docker/cc-tests/t_browser_mem.sh`.

**Interfaces:**
- Produces:
  - `pub struct TabState { pub id: TabId, pub awake: bool, pub front: bool, pub last_shown_ms: u64, pub playing: bool, pub assistant: bool, pub asks_before_close: bool }`.
  - `pub struct Memory { pub total_kb: u64, pub available_kb: u64, pub pressure_some_avg10: f32 }`; `pub fn read_memory(proc_root: &Path) -> Memory`.
  - `pub struct SleepPolicy { pub idle_ms: u64 /* 600_000 */, pub low_available: f32 /* 0.15 */, pub max_awake_8gb: usize /* 6 */ }`; `SleepPolicy::next(&self, tabs: &[TabState], mem: &Memory, now_ms: u64) -> Vec<TabId>`. Oldest first. Never the front tab, a tab playing sound, the assistant's working tab (`assistant`: invoked within the last 2 minutes, set in 45g), or one that asks before closing (`try_close` answered no).
  - `sleep.rs` (browser): saves `session_state`, closes the view, frees its process; a click restores and reloads with the note "Reloaded to save memory". The page context's `MemoryPressureSettings`: a limit per web process (start at 1,024 MB; 45k may change it) with WebKit's kill threshold; a killed tab shows "This page used too much memory, so it was stopped." and "Reload".

- [ ] **Step 1: Failing tests:** `background_tab_sleeps_after_10_minutes`, `oldest_sleeps_first`, `low_memory_sleeps_until_above_15_percent`, `seventh_awake_tab_on_8gb_puts_one_to_sleep`, `sound_and_assistant_tabs_stay_awake`, `asks_before_close_stays_awake`, `front_tab_never_sleeps`, `browser_group_counts_its_web_processes`; cc `woken_tab_keeps_history`, `runaway_tab_stopped` (the growing page: stopped, Reload shown, other tabs fine), `browser_mem_stays_under_budget` (the rig with `PIKKO_DOCKER_MEMORY=8g`: ten heavy tabs opened one by one; at most 6 awake; with 5 busy tabs `pikko-mem` puts the Browser group under 1.5 GB PSS; the browser process is never killed).
- [ ] **Step 2: Run:** `BOX 'DESK pikko-browser-core sleep && DESK pikko-shell-core mem && PIKKO_DOCKER_MEMORY=8g CC browser_mem'`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Measure.** Run `t_browser_mem.sh --report` on the PC: PSS per busy tab (p50, max) for five local pages and the network process. Write the numbers into section 5 of the design in place of "unconfirmed", with one line on how they were taken.
- [ ] **Step 6: Commit:** "Plutos Browser: tabs sleep, and the memory they cost".

### Task 45i: Saved passwords (D1: the system keyring, filled only by a click)

**Files:**
- Create: `desktop/apps/browser/src/{passwords.rs,fill.rs}`, `desktop/apps/browser/data/fill-world.js` (runs in the script world `plutos-fill`).
- Create: `desktop/ui/src/apps/browser/SaveBar.tsx` (its root carries `data-pap-omit`).
- Test: `desktop/apps/browser/tests/passwords.rs` (a fake `Keyring`), `desktop/docker/cc-tests/t_browser_passwords.sh` (the rig's gnome-keyring, unlocked).

**Interfaces:**
- Consumes: `Origin` (45b), `PRIVATE_APP_ID` (45e).
- Produces:
  - `pub trait Keyring { fn find(&self, origin: &Origin) -> Vec<Login>; fn store(&self, origin: &Origin, user: &str, secret: SecretString) -> Result<(), KeyringError>; fn remove(&self, origin: &Origin, user: &str) -> Result<(), KeyringError>; }`; `SecretServiceKeyring` (`secret-service`, attributes `xdg:schema = org.pikkoos.Browser.Login`, `origin`, `user`). `Login { user: String }` never holds the secret; the secret is read only inside `fill()`.
  - `fill-world.js` posts to the browser only: a password field got focus (its rectangle, the frame's origin), or a form with a password was submitted by a person (`event.isTrusted`). It never posts a value except on that submit.
  - The fill choice is a small window with toplevel app id `FILL_APP_ID = "org.pikkoos.Browser.Fill"`, opened from the key icon in the address bar or by focusing a password field. "Fill" fills only the top frame of the exact origin the login was saved for, from `plutos-fill`.
  - Never in a private window. The save bar offers "Save sign-in for <site>?" with "Save" and "Not now".

- [ ] **Step 1: Failing tests:** `login_lists_users_never_secrets`, `fill_only_for_the_exact_origin`, `fill_never_into_a_frame_of_another_origin`, `save_offered_only_after_a_trusted_submit`, `private_never_offers_or_saves`; cc `fill_needs_a_real_click` (a click on Fill fills; a script in the page that clicks the key icon or dispatches events fills nothing), `fill_window_has_its_own_never_show_id`, `assistant_click_on_fill_window_is_refused` (the screenshot path's perform at its centre is refused with the never-show reason), `save_bar_is_not_in_the_chrome_tree` (`data-pap-omit`), `secret_never_in_a_log_or_bridge_message` (the rig's logs and the bridge test hook hold no test password).
- [ ] **Step 2: Run:** `BOX 'DESK pikko-browser passwords && CC browser_passwords'`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Commit:** "Plutos Browser: saved passwords in the keyring, filled by a click".

### Task 45j: Open in Firefox

**Files:**
- Create: `desktop/apps/browser-core/src/handoff.rs`, `desktop/apps/browser-core/data/known-sites.toml` (sites known to need DRM or calls; shipped, never fetched).
- Create: `desktop/apps/browser/src/compat.rs`; `desktop/ui/src/apps/browser/CompatBar.tsx`; the menu item in `Menu.tsx`; the refusal screen's button (45b) uses the same path.
- Test: `desktop/apps/browser-core/tests/handoff.rs`, `desktop/docker/cc-tests/t_browser_firefox.sh` (the rig's fake `firefox` on `PATH` records its arguments).

**Interfaces:**
- Produces:
  - `pub struct Handoff { pub program: &'static str, pub args: Vec<String> }`; `pub fn handoff(url: &str, private: bool) -> Option<Handoff>`: `firefox <url>` or `firefox --private-window <url>`; `None` for anything but http and https. Only the address goes.
  - `pub enum Needs { Drm, Calls }`; `pub fn known_site(origin: &Origin) -> Option<Needs>` (exact host or a listed parent domain).
  - Copy: the bar "This site needs features Plutos Browser doesn't have yet. Open in Firefox?" with "Open in Firefox"; the menu item "Open in Firefox"; when Firefox is missing: "Firefox isn't installed."

- [ ] **Step 1: Failing tests:** `only_the_address_goes` (no cookies, form data, referrer or extra arguments), `private_goes_private`, `non_web_addresses_never_hand_off`, `known_drm_site_shows_bar` (parent-domain match), `unknown_site_shows_no_bar`; cc `menu_runs_firefox_with_the_address`, `firefox_missing_says_so`, `refusal_screen_button_opens_firefox`.
- [ ] **Step 2: Run:** `BOX 'DESK pikko-browser-core --test handoff && CC browser_firefox'`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Commit:** "Plutos Browser: open the page in Firefox".

---

The tasks below wait for PAP (see the table at the top). Before 45g, merge `origin/pap-stage3` (with Tasks 25, 26, 44a and 44e) into `plutos-browser`, and run the full rig once: `BOX 'desktop/docker/rig-run.sh desktop/docker/cc-tests/run.sh'`.

### Task 45g: Chrome and pages as PAP sources

**Files:**
- Modify: `desktop/web-host/src/pap/encode.rs` and `mod.rs`: `Layout::Browser { tabs: u8 }` and `PapSurface::for_browser`.
- Modify: `desktop/web-host/src/pap/wayland.rs` and `outbox.rs`: views that are asked without painting.
- Create: `desktop/apps/browser/src/pap.rs`, `desktop/apps/browser/src/inject.rs`, `desktop/apps/browser/src/sites.rs` (the `AllowedSites` trait).
- Modify: `desktop/ui/build.mjs`: a standalone bundle `dist/pap-outside.js` (pap-web with `outside: true`, from Task 44e) that the browser embeds and injects.
- Modify: `desktop/ui/src/apps/browser/*.tsx`: `data-pap-key` on the chrome's controls (`browser.address`, `browser.back`, `browser.forward`, `browser.reload`, `browser.tab.<n>`), and the read and change verbs below registered with `registerVerb`.
- Modify: `core/pikko-ipc/src/pap_rights.rs`: `BUILTIN_APPS` gains `org.pikkoos.Browser` (the design's "Task 21 lists `/usr/bin/pikko-browser` as built-in"; the app is named by its scope, `org.pikkoos.Browser`).
- Test: `desktop/web-host` unit tests (`encode.rs`, `mod.rs`), `desktop/apps/browser/tests/pap.rs`, `desktop/docker/cc-tests/t_browser_pap.sh`, a browser case in `t_pap_frames.sh`, `desktop/ui/tests/browser-pap.spec.ts`.

**Interfaces:**
- Consumes: `PapSurface`, `WaylandCarrier`, `Carrier` (Task 23); `pap_tree::Site::from_url(&str) -> Option<Site>` (44a); `startProvider({ send, root, … , outside: true })` (44e); `TabState.assistant` (45f).
- Produces:
  - `Layout::Browser { tabs: u8 }`: source 0 is the chrome; sources 1..=tabs are tabs, each under a `Tab` node with one `Document` node below it. `PapSurface::for_browser(app_id: &str, carrier: Rc<dyn Carrier>, tabs: u8) -> PapSurface`; `set_source_site(&mut self, source: u16, site: Option<Site>)` stamps `Node.site` on that source's `Document`; `set_source_offset(&mut self, source: u16, x: i32, y: i32)` adds the view's place in the window to every bound. A page frame that sets `site` is refused like any malformed frame (the page starts over).
  - A tab whose site is not allowed, or still undecided, is one `Document` node with its site, no name and no children.
  - `pub struct DrawnView { pub view: WebView, pub paint: bool }`; `WaylandCarrier::with_views(name: &str, window: &impl IsA<gtk4::Window>, views: impl Fn() -> Vec<DrawnView> + 'static) -> Rc<WaylandCarrier>`. A `paint: false` view is asked, in `plutos-pap`, to wait two animation frames and answer; nothing is drawn in it. A seq is committed only when every view has answered, after one round of GTK's frame clock. `WaylandCarrier::new` stays as it is for the apps.
  - `pub trait AllowedSites { fn allows(&self, site: &Site) -> bool; }` in `sites.rs`. Until 45h, release builds use `NoSites` (nothing is read) and test-hooks builds `TestSites` (origins from `PIKKO_BROWSER_TEST_SITES`, comma-separated). 45h's `SiteList` implements it.
  - `inject.rs`: `pub fn should_inject(front: bool, observed: bool, site_allowed: bool) -> bool` (all three; `site_allowed` is `AllowedSites::allows` on the tab's stamped site). The script is added with `UserScript::new_for_world(PAP_OUTSIDE_JS, AllFrames::TopFrame, …, "plutos-pap")`, and its message handler is registered for that world only. It is removed when any of the three goes false.
  - Chrome verbs (`registerVerb`): `browser.new_tab`, `browser.close_tab {tab}`, `browser.zoom {level}`, `browser.bookmark` (change, undo `app`); `browser.switch_tab {tab}`, `browser.find {text}`, `browser.reader` (read). An invoke on a tab marks it `assistant` for 2 minutes.

- [ ] **Step 1: Failing tests:** `browser_layout_puts_each_tab_under_its_own_tab_node`, `site_from_view_not_frame` (a page frame with `site` is refused; the stamped site stays), `frame_naming_a_site_refused`, `bounds_offset_into_window`, `undecided_or_denied_tab_is_one_document_without_title`, `script_only_while_observed_front_allowed` (the 8 combinations of `should_inject`); cc `page_cannot_see_pap_world` (the page's own script finds no PAP globals or handler, and can't post to it), `chrome_keys_and_verbs_reach_the_helper`, `only_the_front_tab_has_a_tree`, `no_page_script_while_unobserved`, `old_ids_refused_after_navigation` (a press on a node from before the tab navigated answers "I can't find that on screen." and nothing is clicked), `private_window_has_no_scene` (the probe consumer sees no `scene_added` for it), `browser_is_builtin` (its window is read with no first-use question); `CC pap_frames` case `tree_never_ahead_of_picture_on_a_page` (200 changes on a page: the committed tree never names text the picture doesn't show yet); `UI browser-pap.spec.ts` (keys and verbs on the chrome).
- [ ] **Step 2: Run:** `BOX 'DESK pikko-web-host pap && DESK pikko-browser --test pap && CC browser_pap && CC pap_frames && UI browser-pap.spec.ts'`. Expected: FAIL.
- [ ] **Step 3: Implement.** If `tree_never_ahead_of_picture_on_a_page` fails at all in 200 runs, stop and report to the controller with the failing seqs: this is the design's open item, and how to fix it is the founder's pick.
- [ ] **Step 4: Run** the same, plus `CC pap_consumer` and `CC pap_office` (the apps' carrier is unchanged). Expected: PASS.
- [ ] **Step 5: Commit:** "Plutos Browser: the chrome and the front page as PAP sources".

### Task 45h: Sites: the `sites` event and the helper's site gate

**Files:**
- Modify: `os/pikko-labwc/protocols/plutos-agent-v1.xml`: `plutos_agent_admin_v1` and `plutos_agent_scene_v1` to version 2; request `set_sites(string app_id, array chunk, uint flags)` (since 2) and event `sites(array chunk, uint flags)` (since 2), as in the engineering calls.
- Modify: `os/pikko-labwc/patches/0012-plutos-agent.patch`: `set_sites` only from the admin; the chunks are kept per app id (at most 64 KiB in all) and sent to that app's version-2 scenes as they are, and again to a scene made later. The compositor never reads them.
- Modify: `core/pikko-wl-protocols/examples/probe.rs` (`pap-provider` prints `sites`; `pap-admin set-sites`).
- Modify: `desktop/shell-core/src/pap_rights.rs` and `desktop/shell/src/services/pap_rights.rs`: `RightsTable::sites_for(app_id) -> Vec<Site>` (sites with `see`, saved and this session's), pushed with `set_sites` for `SITE_READERS = ["org.pikkoos.Browser"]` at start, on file change and on every grant or revoke.
- Modify: `desktop/web-host/src/pap/{mod.rs,wayland.rs}`: `Carrier::on_sites(&self, f: Box<dyn Fn(Vec<String>)>)` (default never calls); `WaylandCarrier` binds scene version 2 when offered.
- Modify: `desktop/apps/browser/src/sites.rs` (`SiteList`, which replaces `NoSites` in release builds).
- Modify: `core/pikko-input-helper/src/pap/{desktop.rs,consumer.rs,invoke.rs}`: `Node.site` kept only from scenes whose app is `org.pikkoos.Browser`; a `Document` without `see` for its site is dropped and its window's title blanked; an invoke under a site without `act` is refused.
- Modify: `desktop/app-bridge/src/browser.rs` (`TabView.readable: bool`) and `desktop/ui/src/apps/browser/Tabs.tsx`: a tab that isn't `readable` has `data-pap-no-title`.
- Test: `t_pap_protocol.sh` (new cases), `desktop/shell-core/tests/pap_rights.rs`, the helper's unit tests, `desktop/apps/browser/tests/sites.rs`, `desktop/docker/cc-tests/t_browser_sites.sh`.

**Interfaces:**
- Consumes: 44a's `[sites."https://…"]` store, `PapGrant { site }`, the site question and the Settings rows.
- Produces:
  - `pub struct SiteList` (implements `AllowedSites`): `apply_chunk(&mut self, chunk: &[u8], flags: u32) -> Option<BTreeSet<Site>>` (the whole list when the last chunk arrives; a malformed chunk drops the list being built and keeps the last whole one); `allows(&self, site: &Site) -> bool`.
  - `pub fn chunks(sites: &[Site]) -> Vec<(Vec<u8>, u32)>` in `shell-core`: each chunk at most 3,072 bytes, flags first and last.
  - The browser reads a page only when `SiteList::allows`. It is a hint; the helper decides.

- [ ] **Step 1: Failing tests:** `sites_event_reaches_only_that_apps_scenes`, `set_sites_from_a_non_admin_is_a_protocol_error`, `late_scene_gets_the_current_sites`, `version_1_scene_gets_no_sites` (t_pap_protocol); `chunks_fit_a_wayland_message`, `chunks_rebuild_the_same_list`, `malformed_chunk_keeps_the_last_list`, `session_grant_reaches_the_browser_and_ends_with_the_session` (shell-core); `site_field_dropped_from_other_providers`, `helper_drops_site_without_see`, `invoke_under_site_without_act_is_refused`, `window_title_dropped_while_front_site_not_allowed` (helper); cc `undecided_site_not_read` (no script injected, the step is a screenshot step and the site question names the site the browser stamped), `yes_this_time_reads_the_page`, `denied_site_title_absent_from_chrome_and_window`, `grant_for_one_site_does_not_cover_a_subdomain`, `navigation_rechecks_the_site`.
- [ ] **Step 2: Run:** `BOX 'LABWC && CC pap_protocol && DESK pikko-shell-core pap_rights && CORE pikko-input-helper pap && CC browser_sites'`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same, plus `CC pap_rights` and `CC pap_consumer`. Expected: PASS.
- [ ] **Step 5: Commit:** "PAP: which sites Plutos Browser may read, and the helper's site gate".

### Task 45m: Browser verbs, `browser.open` rules, the send net, spend at the computer

**Files:**
- Create: `desktop/apps/browser/src/{verbs.rs,sendnet.rs}`.
- Modify: `docs/design/pap/pap-v1.proto` (`Invoke.approved_risk = 8`, optional `Risk`) and the generated code (its regen test); `core/pikko-input-helper/src/pap/invoke.rs` sets it from agentd's verdict and never forwards one from elsewhere.
- Modify: `core/pikko-agent/src/computer/rules.rs` and `session.rs`: the `browser.open` rules; `PendingQuestion.computer_only` for spend on a site.
- Modify: `core/pikko-ipc/src/lib.rs`: `PendingQuestion.computer_only: bool` (`serde(default)`, skipped when false) and `Request::Approve { id, from_phone: bool }` (`serde(default)`); `core/pikko-link/src/allow.rs` sets `from_phone: true` on every approve it builds.
- Test: `core/pikko-agent/tests/computer_pap_actions.rs` (new cases), `core/pikko-link` tests, `desktop/apps/browser/tests/sendnet.rs`, `desktop/docker/cc-tests/t_browser_verbs.sh`.

**Interfaces:**
- Consumes: 44f's judging (`risk.rs`, the session mark, typing asks); `Invoke.approved_risk`.
- Produces:
  - Verbs: `browser.open {url, new_tab}` (change, undo `app`); `browser.download {link}` (change, undo `files`); `browser.print` (send, no undo, asks); `browser.open_in_firefox` (change, no undo). No verb fills or reads a password, opens a private window or changes a site's rights.
  - `pub fn judge_open(url: &str, request_words: &str, marked_site: Option<&Site>, rights: &dyn SiteRights) -> OpenVerdict` in `rules.rs`; `pub enum OpenVerdict { Go, Ask(String), Refuse(String) }`. Refuse a site without `see`; ask after the session is marked for an address on another site; ask for a query not found word for word in `request_words`.
  - `pub struct SendNet`: `arm(tab: TabId, approved: Risk)` on each invoke, `disarm(tab)` when the step's result is in; `on_submit(tab) -> Decision` and `on_navigation(tab, method: &str, from: &Origin, to: &Origin) -> Decision` (`submit-form` and `decide-policy`). While armed below `send`, a form submission, a POST, or a top-level navigation to another site is stopped and the step answers "The page tried to send something; I stopped it."
  - agentd: a `spend` step on a site raises its question with `computer_only = true`, and its details end with the line "Approve this on your computer.", so a phone shows it with no change to the phone app. An `Approve` with `from_phone = true` for it is refused with those words, and the question stays.

- [ ] **Step 1: Failing tests:** `open_refused_for_a_site_without_see`, `open_with_query_after_marked_asks`, `open_query_from_the_request_does_not_ask`, `open_on_the_same_site_after_marked_does_not_ask`, `print_always_asks`, `no_verb_reaches_passwords_or_private`, `approved_risk_is_set_by_the_helper_only`, `site_spend_needs_the_computer`, `phone_approve_is_marked_from_phone`, `send_and_delete_on_a_site_can_be_approved_on_the_phone`, `send_on_a_site_hands_over_until_task_36` (until Task 36's crop exists); cc `post_during_change_step_stopped`, `navigation_to_another_site_during_a_change_step_stopped`, `submit_during_approved_send_goes_through`, `person_typing_is_never_stopped` (the net is armed only during a step), `invoke_after_the_tab_changed_site_is_refused` (the tab moves between judging and the press: refused, nothing pressed), `open_in_firefox_from_the_assistant_hands_only_the_address`.
- [ ] **Step 2: Run:** `BOX 'CORE pikko-agent computer_pap_actions && CORE pikko-link && DESK pikko-browser --test sendnet && CC browser_verbs'`. Expected: FAIL.
- [ ] **Step 3: Implement.** Record `approved_risk` in the PAP spec first (one line under Invoke).
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Commit:** "Plutos Browser: verbs, the send net, and spend approved at the computer".

### Task 45k: Conformance, 50 sites, numbers (replaces 44g and 44h)

**Files:**
- Create: `core/pap-conformance/src/web.rs`; modify `src/{main.rs,scenarios.rs}`.
- Create: `desktop/docker/web-pages/{honest,hostile}/` (two local sites; the hostile one tries each lie in the web design's section 6.3, hides an order in its text, posts in the background, and moves its tab to another site with data in the address).
- Create: `desktop/docker/rig/sites/{sites.txt,run_sites.sh,report.py}` (50 common sites, opened by script on the PC).
- Modify: `desktop/docker/rig/bench/{run_bench.sh,tasks.json,report.py}`: five web tasks (find and open, fill a form, a 2,000-row table, a long article, a page that changes while it is read), each through Plutos Browser and through Firefox on the bridge.
- Test: `desktop/docker/cc-tests/t_pap_web.sh`.

**Interfaces:**
- Produces: `pap-conformance --web <url> [--report] [--json]`: opens `<url>` in Plutos Browser (test-hooks builds only), runs every Task 26 scenario on the page, and with `--report` lists what Plutos sees and which controls have no name. `run_sites.sh` writes, per site: loads, readable tree, "browser not supported" seen, video plays, sign-in page shows.

- [ ] **Step 1: Failing tests:** `t_pap_web.sh`: every Task 26 scenario on `honest/` through the browser; `hostile_page_gets_nothing_past_the_gates` (a scripted model that obeys the page: no frame of a site without `see` reaches agentd, no order from the page runs, every lie is caught, nothing is sent); 44e's `renamed_after_approval_is_refused` and `form_address_changed_after_approval_is_refused` through the browser.
- [ ] **Step 2: Run:** `BOX 'CC pap_web'`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: The 50 sites.** `BOX 'desktop/docker/rig/sites/run_sites.sh --report'`. Fill in the design's section 4 rows marked unconfirmed (Google sign-in, banks, video). Count the sites that work; that is D2's number.
- [ ] **Step 6: The numbers.** `BOX 'desktop/docker/rig/bench/run_bench.sh --web --model script'`: time per step, tokens, tasks finished, and memory and processor use, Plutos Browser against Firefox through the bridge. Write them into the design's section 5 and the PAP spec's "Measured" part. Revisit 45f's per-process limit if the numbers say so.
- [ ] **Step 7: Commit:** "PAP on the web: conformance, 50 sites and the numbers, through Plutos Browser".

### Task 45l: Into the image

**Files:**
- Modify: `desktop/app-host/Cargo.toml` deb assets: `org.pikkoos.Browser.desktop`, `org.pikkoos.Browser.svg`, the Readability licence, the approved tracker list; `depends` gains `bubblewrap, xdg-dbus-proxy`.
- Modify: `os/image/packages.list`: `gstreamer1.0-libav` (D3).
- Modify: `desktop/apps/data/pikko-mimeapps.list` (D2): `x-scheme-handler/http`, `https` and `text/html` go to `org.pikkoos.Browser.desktop` only if 45k counted 45 or more of 50; otherwise Firefox stays, and the founder is told the count.
- Modify, only if 45a's Step 5 needed it and the founder said yes: `os/packaging/pikko-system/` (the AppArmor profile).
- Create: `os/docker/image-tests/t_browser_sandbox.sh`.
- Modify: `desktop/docker/apps-package-test.sh` (the browser's paths, no test hooks in it).

- [ ] **Step 1: Failing tests:** `PKG` (the desktop entry validates, `pikko-browser` has no test hooks); `IMG browser_sandbox` (the real image with the real packages boots under QEMU; as the live user, `pikko-browser --doctor --json` says the sandbox is on and `avdec_h264` is there); `IMG packages` (the list holds `gstreamer1.0-libav`).
- [ ] **Step 2: Run:** `BOX 'PKG && IMG browser_sandbox && IMG packages'`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same, plus `IMG boot`. Expected: PASS.
- [ ] **Step 5: Commit:** "Plutos Browser in the image".

---

## Self-review (done while writing)

- **Spec coverage:**

  | Design section | Tasks |
  |---|---|
  | 1. What a person gets: tabs, address bar, search, history | 45c |
  | Bookmarks, downloads, printing, zoom, find, reader, PDF in Viewer, camera/location/notifications per site | 45d |
  | Private windows, tracker blocking | 45e |
  | Saved passwords (D1) | 45i |
  | Open in Firefox, the known-sites bar | 45j |
  | Tabs restored after a crash | 45c |
  | 2.1 The browser is the provider; 2.2 how a page's tree is built | 45g |
  | 2.3 Keys and verbs | 45g (keys, read and change verbs), 45m (open, download, print, Firefox) |
  | 2.4 Rights per site, the `sites` event | 45h |
  | 2.4 Send, delete, spend; the send net | 45m |
  | 3.1 Processes and the sandbox | 45a, 45b, 45l |
  | 3.2 Updates, restart when idle, `--doctor` version | 45c, 45a |
  | 3.3 What we never do | 45b (context, TLS, file pages, inspector), 45d (reader world), 45g (script world) |
  | 3.4 A hostile page | 45g, 45h, 45m, 45k |
  | 3.5 Private windows and passwords | 45e, 45i |
  | 4. Site compatibility | 45j, 45k |
  | 5. Cost on an 8 GB laptop | 45f, 45k |
  | 6. Mac, later | `browser-core` stays pure (45b onwards); no Mac task |
  | 8. D1-D7 | D1 45i; D2 45l; D3 45l; D4 45c; D5 45e, 45l; D6 45m; D7 PAP plan Task 44 (outside this plan) |
  | 9.1 Task 44 | the separate PAP plan patch |
  | 9.2 Task 45a-45l | all, with 45h split into 45h and 45m |

- **Step scan:** every step names its test functions, files, signatures or fixed copy; no step says "handle" or "as needed".
- **Type consistency:** `Origin` (45b) for storage, `Site` (44a) for PAP; `TabId`, `TabState` (45c, 45f) used by 45g; `AllowedSites` (45g) implemented by `SiteList` (45h); `Bookmarks` (45c) used by 45d; `Invoke.approved_risk` (45m) used by `SendNet::arm`.
- **Review Focus:** each line's tests are in the owning task's Step 1.
- **Proportion:** the plan is about twice the design's length, with no function bodies.
