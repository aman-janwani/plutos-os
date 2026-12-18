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

**Spec:** `docs/design/2026-12-17-plutos-browser-design.md` (approved by the founder on 17 December 2026 with D1-D7 and the change to Task 44). It keeps the trust rules of `docs/design/2026-12-17-pap-for-web-apps.md` sections 6.1-6.7 (branch `pap-web-outside`), and builds on the PAP spec and plan (`docs/design/2026-12-15-plutos-agent-protocol.md`, `docs/superpowers/plans/2026-12-15-plutos-agent-protocol.md`, branch `pap-stage3`). Section names below are the browser design's unless another document is named. Tasks 45n-45q add the everyday features of a browser like Chrome, from the founder's request of 18 December 2026.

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
| 45n Tabs and windows | 45c, 45d | **now** (after 45c and 45d) |
| 45p Start page and bookmarks | 45c, 45d | **now** (after 45c and 45d) |
| 45q Settings and history pages | 45p | **now** (after 45p) |
| 45o Mouse and keys | 45n, 45q | **now** (after 45n and 45q) |
| 45g Chrome and pages as PAP sources | 45c; PAP Tasks 23 (done on `pap-stage3`), 26 (`pap-t26`, in progress), 44a (after Task 25), 44e (after Task 26) | waits |
| 45h Sites: the `sites` event and the helper's site gate | 45g; PAP Task 24 (done), 44a | waits |
| 45m Browser verbs, `browser.open` rules, the send net, spend at the computer | 45h; PAP 44f | waits |
| 45k Conformance, 50 sites, numbers (replaces 44g, 44h) | 45m, 45d, 45j; PAP Task 26 | waits |
| 45l Into the image | 45k (D2's result), 45n to 45q, the founder's yes on the tracker list (D5) | waits |

- **Branch.** `plutos-browser`, from `origin/main`, in a fresh worktree (`~/code/pikko-browser`). Tasks 45a-45f, 45i, 45j and 45n-45q need nothing from PAP.
- **45n-45q** come from the founder's request of 18 December 2026: the first version gets the everyday features of a browser like Chrome. They are ordered here so each finds what it uses: 45n and 45p can run side by side after 45d; 45q builds on 45p's own pages; 45o comes last, because its menus and keys reach features of all three. The founder may change the split.
- **Not in 45n-45q:** developer tools (out until the founder picks), sync, filling in addresses, translating a page, picture in picture, installing a site as an app. Extensions, DRM video and calls in the browser can't be done on WebKitGTK; Open in Firefox (45j) covers them.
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

For 45n-45q:

- **Windows live in one process.** `Windows` (browser-core) owns every window's `Tabs`; `TabId` is already unique in the process (45c), so a tab keeps its id, view, web process and back list when it moves. A tab never moves into or out of a private window: their sessions differ, and a private tab must never meet a ring.
- **Dragging a tab between windows** uses GTK's own drag (`gdk::Drag::begin` on the window's surface, started when the chrome reports a tab pulled out of the strip), with the private type `application/x-plutos-tab`. Its bytes are a random token made at start and the tab id, never the address. Only a `DropTarget` in a window of this process with the same token takes it; a drag that ends on no target opens a new window. "Move tab to new window" and "Move tab to another window" in the tab menu do the same without a drag. If GTK refuses a drag started this way on Wayland, stop and report to the controller; the menu items stay either way.
- **The session file goes to version 2** (45n): groups per window. A field added with a default needs no new version; a version changes only when an older build would misread the file. Version 2 reads version 1. A file of a newer version is renamed to `session-v<n>.json`, never overwritten, and the browser starts fresh.
- **Own pages** (`plutos://newtab`, `plutos://bookmarks`, `plutos://history`, `plutos://settings`) are the browser's own pages, drawn by chrome-context views (`pikko://app/browser/own/<page>/`) in the page area. They are never loaded in a page view, and a page can't open, link to or frame them. A tab that goes from an own page to a site gets a new page view, so the two contexts never share a view. Own pages are not in a tab's back list. From a private window, Bookmarks, History and Settings open in a normal window.
- **The assistant on own pages** may open and read them but never changes a setting (as with Plutos's Settings): every own page's root carries `data-pap-see-only`. The history list and the new tab page's tiles carry `data-pap-omit`, so the assistant doesn't read the person's history from them. The founder may change the second rule.
- **History and bookmarks grow a version each.** History version 2 (45q) adds a log with one row per visit, so a day can be listed and one visit removed; the per-address table stays for suggestions. Bookmarks version 2 (45p) is a tree with two roots, "Bookmarks bar" and "Other bookmarks". Both migrate in place.
- **Preferences** live in `<profile>/prefs.json` (45p), written like the session file, with unknown fields kept, so an older build never drops a newer setting.
- **Right-click menus are ours.** The browser handles WebKit's `context-menu` signal, returns `true` so WebKit's own menu never shows, and draws the menu in 45d's popover view at the click. Stock items we keep (copy, paste, spelling guesses) keep WebKit's own action (`ContextMenuItem::gaction`), activated on the person's choice. The popover sends back only the item's index; the browser holds the addresses. "Inspect element" is never offered.
- **Keys are Chrome's on Linux,** in one table (`browser-core/src/keys.rs`). Keys that run the browser itself (new tab, new window, close, switch tabs, quit, and Esc in full screen) are caught before the page; the others reach the page first and run only if it didn't take them, as in Chrome. The developer keys (F12, Ctrl+Shift+I, J and C, Ctrl+U) do nothing.
- **"Make default"** is built and tested in 45q but hidden (`OFFER_MAKE_DEFAULT = false`) until 45l shows D2 passed. It changes only the person's own choice, on their click.
- **Own pages and moved tabs in PAP.** 45g reads an own page as part of the chrome (our `pap-web`, not the outside rules, with no site), and a tab moved to another window leaves its old window's scene. 45g's Step 1 lists the tests.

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
- **From the founder's request of 18 December (45n-45q):**
  - **Downloads never run anything.** "Save link as", "Save image as" and "Save page as" all go through 45d's downloads or a file the person chose. The browser never opens, runs or marks as executable what it saved.
  - **Other browsers' files** are read only after the person clicks "Import from Firefox" or picks a file, and only their bookmarks. Never history, cookies, form data or passwords. Passwords are never imported in v1; if the founder ever wants that, they go only to the system keyring (D1), in a task of their own.
  - **Own pages** can't be reached from a page, and the assistant never changes a setting on them.
  - **Full screen** never hides who is showing: the chrome, not the page, names the site, and Esc always leaves.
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
6. **Two windows and a private one.** A tab is dragged out, dropped into another window, moved from the menu, and someone tries to drop it into a private window or drop a forged tab from another program. Expected: the tab keeps its page and process, never crosses into or out of a private window, and a drag carries no address. Tests: 45n `tab_never_moves_between_private_and_normal`, `drop_with_another_token_is_refused`, cc `tab_dropped_into_another_window_keeps_its_page`, `tab_drag_carries_no_address`, `private_window_refuses_a_normal_tab_drop`.
7. **A page that pretends to be the browser.** It goes full screen and draws a fake address bar, sends itself a fake Ctrl+T, eats every key, replaces the right-click menu, and links to `plutos://settings`. Expected: the chrome's notice names the real site, Esc always leaves full screen, script keys never reach the browser, Ctrl+T still works, and own pages never open from a page. Tests: 45o cc `full_screen_notice_drawn_by_chrome`, `esc_always_leaves_full_screen`, `page_script_keys_never_reach_the_browser`, `ctrl_t_works_while_the_page_eats_keys`; 45p cc `own_pages_unreachable_from_a_page`.
8. **Another browser's files.** A Firefox profile with saved passwords, cookies and history, and a bookmarks file full of scripts and `javascript:` links. Expected: nothing under the profile is opened before the click; afterwards only the bookmark files are; no password, cookie or visit comes in; scripts are never run and bookmarklets are dropped. Tests: 45p `only_listed_firefox_files_are_opened`, `firefox_import_brings_no_history`, `javascript_bookmarklets_are_dropped`, `hostile_html_is_text_only`, cc `firefox_profile_untouched_until_the_click`, `imported_file_never_loaded_in_a_view`.
9. **Clearing, saving and own pages.** The person clears the last hour, saves a page, and the assistant opens Settings. Expected: older history stays, downloaded files are never deleted, a saved file is never opened or run, and the assistant can read Settings but not change it, nor read the history list. Tests: 45q `clear_last_hour_keeps_older_visits`, cc `downloads_clear_never_deletes_files`, `saved_file_is_never_opened_or_run`, UI `own_pages_are_see_only`; 45o `private_window_items_omitted_from_tree`.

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
- [ ] **Step 2: Run:** `BOX 'DESK pikko-browser-core handoff && CC browser_firefox'`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Commit:** "Plutos Browser: open the page in Firefox".

### Task 45n: Tabs and windows

A second window; a tab menu with pin, duplicate, mute and reload; close the others or those to the right; drag a tab out and into another window; search open tabs; a strip that scrolls; tab groups with a name and a colour. Start from `plutos-browser` with 45c and 45d merged.

**Files:**
- Create: `desktop/apps/browser-core/src/{windows.rs,groups.rs,tabsearch.rs,tabdrag.rs}`; modify `tabs.rs` (pin, mute, duplicate, close others and to the right, take and insert, groups) and `session.rs` (version 2).
- Create: `desktop/apps/browser/src/{windows.rs,tabdrag.rs}`; modify `window.rs` (one `Browser` per window, all under one `Windows`), `tabs.rs`, `restore.rs` (every window comes back), `bridge.rs`, `popover.rs` (`Popover::TabMenu`, `TabSearch`, `GroupEdit`).
- Modify: `desktop/app-bridge/src/{browser.rs,call.rs,decode.rs}` and the generated `desktop/ui/src/gen/apps/*.ts`.
- Create: popover pages `desktop/ui/src/apps/browser/popover/{TabMenu.tsx,TabSearch.tsx,GroupEdit.tsx}`; modify `Tabs.tsx` (pinned tabs, the speaker icon, group chips, a strip that scrolls), `Menu.tsx` ("New window", "Search tabs").
- Test: `desktop/apps/browser-core/tests/{windows,groups,tabsearch,tabdrag}.rs`, new cases in `tests/{tabs,session}.rs` and `desktop/app-bridge/tests/browser.rs`, `desktop/docker/cc-tests/t_browser_windows.sh`, `desktop/ui/tests/browser-windows.spec.ts`.

**Interfaces:**
- Consumes: `Tabs`, `TabId`, `WindowId`, `TabState`, `TabPage { pinned, muted, group }`, `ClosedTab`, `SavedSession`, `SavedWindow`, `SavedTab`, `SessionFile`, `SESSION_VERSION` (45c core); `PageTabs`, `PageHost` (45c browser); `PopoverView`, `Popover`, `MenuItem` (45d); `PRIVATE_APP_ID`, `open_private_window` (45e).
- Produces:
  - `pub enum WindowKind { Normal, Private }`; `pub enum MoveError { NoSuchTab, NoSuchWindow, Private }`.
  - `pub struct Windows`: `new() -> Windows`, `open(kind: WindowKind) -> WindowId`, `close(WindowId) -> Option<ClosedWindow>`, `reopen_window() -> Option<WindowId>` (the last 5 closed normal windows), `get(WindowId) -> Option<&Tabs>`, `get_mut(WindowId) -> Option<&mut Tabs>`, `kind(WindowId) -> Option<WindowKind>`, `focus(WindowId)`, `list() -> Vec<WindowId>` (last focused first), `window_of(TabId) -> Option<WindowId>`, `move_tab(tab: TabId, to: WindowId, index: usize) -> Result<(), MoveError>`, `detach(tab: TabId) -> Result<WindowId, MoveError>` (a new window of the same kind), `saved() -> SavedSession` (normal windows only), `restore(&SavedSession) -> Windows`. A window whose last tab moves out closes.
  - New on `Tabs`: `pin(TabId, bool)` (pinned tabs stay at the start of the strip, in pin order; `move_to` never puts an unpinned tab among them), `mute(TabId, bool)`, `duplicate(TabId) -> Option<TabId>` (right after it, the same address and back list), `close_others(TabId) -> Vec<ClosedTab>` (pinned tabs stay), `close_right(TabId) -> Vec<ClosedTab>`, `take(TabId) -> Option<(TabState, TabPage)>`, `insert(state: TabState, page: TabPage, index: usize)`.
  - `groups.rs`: `pub struct GroupId(pub u32)`; `pub enum GroupColor { Grey, Blue, Red, Yellow, Green, Pink, Purple, Cyan }`; `pub struct TabGroup { pub id: GroupId, pub name: String, pub color: GroupColor, pub collapsed: bool }`; `pub const MAX_GROUP_NAME: usize = 60`. On `Tabs`: `group(&[TabId]) -> Option<GroupId>` (a new group, the next colour, no name; its tabs move next to the first), `add_to_group(TabId, GroupId)`, `remove_from_group(TabId)`, `edit_group(GroupId, name: &str, color: GroupColor)` (name trimmed, cut at 60 characters), `collapse(GroupId, bool)` (collapsing the front tab's group makes the next tab outside it front), `ungroup(GroupId)`, `close_group(GroupId) -> Vec<ClosedTab>`, `groups() -> &[TabGroup]`. A pinned tab is never in a group. `TabPage.group` holds the `GroupId`'s number.
  - `session.rs`: `SESSION_VERSION = 2`; `SavedWindow.groups: Vec<SavedGroup>`; `SavedGroup { id: u32, name: String, color: GroupColor, collapsed: bool }`. `SessionFile::load` reads versions 1 and 2; a newer version is renamed to `session-v<n>.json` and `None` is returned.
  - `tabsearch.rs`: `pub struct TabHit { pub window: WindowId, pub tab: TabId, pub title: String, pub url: String }`; `pub fn search_tabs(windows: &Windows, asking: WindowId, text: &str, limit: usize) -> Vec<TabHit>`. From a normal window it lists the tabs of every normal window; from a private window, only that window's tabs. Empty text lists all, last shown first. It reads only the tab list.
  - `tabdrag.rs`: `pub const TAB_MIME: &str = "application/x-plutos-tab"`; `pub struct DragToken([u8; 16])` (`DragToken::random()` once per process); `pub fn drag_payload(token: &DragToken, tab: TabId) -> Vec<u8>` (hex token, a colon, the id; nothing else); `pub fn parse_drop(token: &DragToken, bytes: &[u8]) -> Option<TabId>`; `pub fn drop_index(strip: &[(TabId, i32, i32)] /* x, width, from the chrome */, x: i32) -> usize`.
  - Browser `windows.rs`: one `Browser` (45b's window) per `WindowId`; `Ctrl+N` and "New window" open a normal one; private windows stay 45e's, registered as `WindowKind::Private`. `tabdrag.rs`: the drag and the window's `DropTarget`, as in the engineering calls; a muted tab's view gets `WebView::set_is_muted(true)`.
  - `TabOp` gains `Pin { id, pinned }`, `Mute { id, muted }`, `Duplicate { id }`, `Reload { id }`, `CloseOthers { id }`, `CloseRight { id }`, `ToNewWindow { id }`, `ToWindow { id, window, to }`, `Menu { id }` (opens the tab menu in the popover at that tab), `Drag { id }` (the pointer left the strip with the button held). New `AppCall`s: `BrowserGroup { op: GroupOp }` (`New { tabs: Vec<u32> }` with 1 to 500 ids, `Add { id, group }`, `Remove { id }`, `Edit { group, name, color }`, `Collapse { group, collapsed }`, `Ungroup { group }`, `Close { group }`), `BrowserTabSearch { text }` (answers `Vec<TabHitView>`), `BrowserTabGo { window, id }`, `BrowserStrip { tabs: Vec<StripTab { id, x, width }> }`. `MenuItem` gains `NewWindow` and `SearchTabs`.
  - `BrowserState` gains `groups: Vec<GroupView>`, `others: Vec<WindowView { id, title }>` (the other normal windows, for "Move tab to another window"; empty in a private window) and `private: bool`; `TabView` gains `audible: bool`.
  - The strip: tabs shrink to 48 px (pinned ones to 40 px, icon only); past that it scrolls, with the wheel and two arrow buttons, and the front tab is always scrolled into view. A collapsed group shows only its chip.
  - Copy: the tab menu: "New tab to the right", "Add tab to group", "Remove from group", "Move tab to new window", "Move tab to another window", "Reload", "Duplicate", "Pin" / "Unpin", "Mute tab" / "Unmute tab", "Close", "Close other tabs", "Close tabs to the right". The group editor: "Name this group", the colour names, "New tab in group", "Ungroup", "Close group". Tab search: "Search tabs", and "No tabs match." The main menu: "New window", "Search tabs".

- [ ] **Step 1: Failing tests:**
  - core: `second_window_has_its_own_tabs` (a tab opened in window 2 is not in window 1's `list()`); `tab_moves_to_another_window_keeping_its_id_and_back_list` (same `TabId`, same `TabPage.state` bytes); `last_tab_moved_out_closes_its_window`; `tab_never_moves_between_private_and_normal` (`move_tab` and a drop both give `Err(MoveError::Private)`, nothing changes); `reopen_brings_back_a_closed_window` (its tabs, front and groups); `pinned_tabs_stay_at_the_start` (pinning the 4th of 5 tabs puts it at 0; `move_to(unpinned, 0)` lands after the pinned ones); `close_others_keeps_pinned_and_the_tab`; `close_right_closes_only_those_after`; `duplicate_opens_after_with_the_same_back_list`; `muted_flag_is_saved_and_restored`; `group_keeps_its_tabs_together` (grouping tabs 1 and 4 of 5 makes them neighbours); `pinned_tab_cannot_join_a_group`; `collapsing_the_front_tabs_group_moves_front_out`; `group_name_is_trimmed_and_capped`; `session_version_2_saves_windows_groups_and_flags` (round trip of 2 windows, 2 groups, pinned and muted tabs); `version_1_session_still_loads` (45c's fixture file); `newer_session_is_set_aside_not_overwritten` (a version 3 file ends as `session-v3.json`, byte for byte); `tab_search_matches_title_and_address_in_normal_windows_only` (a private window's tab is never a hit from a normal window, and the other way round); `payload_has_no_address` (the payload of a tab on `https://example.com/secret` holds neither `example` nor `secret`); `drop_with_another_token_is_refused`; `drop_index_is_the_gap_nearest_the_pointer`.
  - bridge: `tab_menu_and_group_calls_decode` (each new `TabOp` and `GroupOp` in its exact shape), `group_with_no_or_too_many_tabs_is_refused` (0 and 501 ids), `long_group_name_is_refused` (over 60 characters, before the core trims).
  - cc: `ctrl_n_opens_a_second_window`; `both_windows_restore_after_crash` (2 windows with 3 and 2 tabs, `kill -9`, start: both, with their fronts and back lists); `tab_dragged_out_opens_a_window` (the test hook ends a drag on no target); `tab_dropped_into_another_window_keeps_its_page` (the same `WebKitWebProcess` pid before and after, no new load, back list intact); `tab_drag_carries_no_address` (the drag's offered types are only `TAB_MIME`, and its bytes match the payload pattern); `private_window_refuses_a_normal_tab_drop`; `muted_tab_plays_no_sound` (`is_muted()` on the view, and the rig's PipeWire monitor of the browser's stream reads silence while the sound page plays); `close_others_runs_each_pages_close_question` (a `beforeunload` page among them stays open).
  - UI `browser-windows.spec.ts`: the tab menu's items in order, pin and unpin, the speaker icon and mute, 40 tabs scroll and the front one stays in view, the group chip with its name and colour, a collapsed group, tab search typing and arrow keys, "No tabs match.".
- [ ] **Step 2: Run:** `BOX 'DESK pikko-browser-core && DESK pikko-app-bridge browser && CC browser_windows && UI browser-windows.spec.ts'`. Expected: FAIL.
- [ ] **Step 3: Implement.** Keep 45c's `Tabs` calls as they are; 45f and 45g use them.
- [ ] **Step 4: Run** the same, plus `CC browser_tabs` and `UI browser-tabs.spec.ts` (45c's tests still pass). Expected: PASS.
- [ ] **Step 5: Commit:** "Plutos Browser: windows, the tab menu, dragging tabs, tab search and groups".

### Task 45p: Start page and bookmarks

A new tab page with the sites you open most, from your own history only. A bookmarks bar, folders, and a page to sort them. Bookmarks in from Firefox and from any browser's HTML file, and out the same way. Start from `plutos-browser` with 45c and 45d merged.

**Files:**
- Create: `desktop/apps/browser-core/src/{own.rs,prefs.rs,tiles.rs,import.rs}`; modify `bookmarks.rs` (folders, version 2), `omnibox.rs` (`Input::Own`), `history.rs` (`top`).
- Create: `desktop/apps/browser/src/{own.rs,import.rs,favicons.rs}`; modify `tabs.rs` (a tab shows a page view or an own view), `views.rs` (page views refuse `plutos:` and `pikko:`), `bridge.rs`, `popover.rs` (`Popover::BookmarkFolder`, `BookmarkEdit`).
- Create: `desktop/ui/src/apps/browser/own/{newtab,bookmarks}/index.tsx` (add `browser/own/newtab` and `browser/own/bookmarks` to `subpages` in `desktop/ui/build.mjs`), `desktop/ui/src/apps/browser/BookmarksBar.tsx`, popover pages `BookmarkFolder.tsx` and `BookmarkEdit.tsx`.
- Create: `desktop/apps/browser-core/tests/fixtures/bookmarks/{chrome.html,firefox.html,hostile.html}`; Firefox profiles are built by the tests in a temporary home (`places.sqlite` with the `moz_places` and `moz_bookmarks` columns Firefox uses and its root guids `toolbar_____`, `menu________`, `unfiled_____`; beside it a `logins.json`, `key4.db`, `cookies.sqlite` and `formhistory.sqlite` that must never be opened).
- Modify: `desktop/docker/rig.Dockerfile`: `inotify-tools`, if it is missing.
- Test: `desktop/apps/browser-core/tests/{own,prefs,tiles,import}.rs`, new cases in `tests/{bookmarks,omnibox,history}.rs`, `desktop/docker/cc-tests/t_browser_start.sh`, `desktop/ui/tests/browser-start.spec.ts`.

**Interfaces:**
- Consumes: `History`, `Visit`, `Bookmarks`, `BookmarkId`, `Input`, `classify` (45c); `BookmarkOp`, `PopoverView`, `Popover` (45d); `Origin` (45b); `ShellViews` (web-host); `PRIVATE_APP_ID` (45e).
- Produces:
  - `own.rs`: `pub const OWN_SCHEME: &str = "plutos"`; `pub enum OwnPage { NewTab, Bookmarks }` (45q adds `History` and `Settings`); `OwnPage::from_address(&str) -> Option<OwnPage>` (`plutos://newtab`, `plutos://bookmarks`, scheme and name in any case; anything with a path, query, fragment, user or port is `None`); `OwnPage::address(self) -> &'static str`. `classify` gains `Input::Own(OwnPage)`; a tab with no address shows the new tab page.
  - `prefs.rs`: `pub struct Prefs { pub bookmarks_bar: bool /* false: the bar shows on the new tab page only */, pub hidden_tiles: Vec<String> /* origins */ }`, every field `serde(default)`, plus the fields this build doesn't know (kept as they were); `pub struct PrefsFile`; `PrefsFile::load(path) -> Prefs` (missing or unreadable gives the defaults); `PrefsFile::save(path, &Prefs) -> io::Result<()>` (temporary file and rename), at `<profile>/prefs.json`.
  - `History::top(&self, limit: usize) -> Vec<Visit>` (most visits, then latest, http and https only). `tiles.rs`: `pub struct Tile { pub origin: String, pub url: String, pub title: String }`; `pub fn tiles(top: &[Visit], hidden: &[String], limit: usize) -> Vec<Tile>` (one per origin, at most 8 shown).
  - `bookmarks.rs` version 2: one table of nodes (`id, parent, position, kind, title, url, added_ms`), `PRAGMA user_version = 2`; version 1's bookmarks move into the bar in their order. `pub enum Root { Bar, Other }`; `pub struct FolderId(pub i64)`; `pub enum Node { Link(Bookmark), Folder { id: FolderId, title: String, children: Vec<Node> } }`; `Bookmarks::root(Root) -> FolderId`, `add_in(folder: FolderId, index: Option<usize>, url: &str, title: &str) -> rusqlite::Result<BookmarkId>`, `new_folder(parent: FolderId, title: &str) -> rusqlite::Result<FolderId>`, `move_link(BookmarkId, FolderId, usize)`, `move_folder(FolderId, FolderId, usize) -> Result<(), BookmarkError>` (`IntoItself` for itself or a folder inside it), `edit_link(BookmarkId, title: &str, url: &str)`, `rename_folder(FolderId, &str)`, `remove_folder(FolderId) -> Result<usize, BookmarkError>` (its bookmarks too; `Root` for the two roots), `tree() -> Vec<Node>`, `children(FolderId) -> Vec<Node>`, `import(into: FolderId, nodes: &[ImportNode]) -> rusqlite::Result<ImportCount>` (one transaction). 45c's `add`, `remove`, `list`, `matches` and `find` keep their meaning; `add` puts a bookmark at the end of the bar. At most 100,000 nodes.
  - `import.rs`: `pub enum ImportNode { Link { url: String, title: String }, Folder { title: String, bar: bool, children: Vec<ImportNode> } }`; `pub struct ImportCount { pub added: usize, pub already: usize, pub dropped: usize }`; `pub fn parse_bookmarks_html(text: &str) -> Result<Vec<ImportNode>, ImportError>` (the Netscape bookmark file every browser exports; read as text, never rendered; a folder with `PERSONAL_TOOLBAR_FOLDER="true"` is `bar`); `pub fn to_bookmarks_html(tree: &[Node]) -> String`; `pub struct FirefoxProfile { pub name: String, pub dir: PathBuf }`; `pub fn firefox_profiles(home: &Path) -> Vec<FirefoxProfile>` (`.mozilla/firefox/` and `snap/firefox/common/.mozilla/firefox/`; the default in `installs.ini` first); `pub const FIREFOX_FILES: [&str; 4] = ["profiles.ini", "installs.ini", "places.sqlite", "places.sqlite-wal"]`; `pub fn open_profile_file(dir: &Path, name: &str) -> Result<File, ImportError>` (`NotAllowed` for any other name; the only way the importer opens a file); `pub fn read_firefox_bookmarks(profile: &FirefoxProfile, scratch: &Path) -> Result<Vec<ImportNode>, ImportError>` (copies `places.sqlite` and its `-wal` into `scratch`, opens the copy read-only, reads bookmarks only, deletes the copy). Only http and https links come in; others (`javascript:`, `data:`, `file:`, `place:`) are counted in `dropped`. At most 10,000 links, 16 folders deep, titles cut at 300 characters, files over 16 MB refused. An address already bookmarked is counted in `already`. Everything lands in a new folder in "Other bookmarks": "From Firefox" or "Imported"; a file's bar folder lands in the bar.
  - Browser `own.rs`: `pub struct OwnView`; `OwnView::new(views: &ShellViews, page: OwnPage) -> OwnView` (a chrome-context view at `pikko://app/browser/own/<page>/`). A tab holds `TabContent::Web(WebView)` or `TabContent::Own(OwnView)`; changing from one to the other makes a new view and drops the old. Page views' `decide-policy` ignores every `plutos:` and `pikko:` navigation, new window and frame.
  - `favicons.rs`: favicons on for the lasting page session only (`WebsiteDataManager::set_favicons_enabled(true)`); a tile's icon comes from WebKit's `FaviconDatabase` as PNG bytes, sent as a `data:` URL, or the site's first letter. Nothing is fetched for a tile.
  - Browser `import.rs`: runs only on `BookmarkOp::ImportFirefox`, `ImportFile` or `ExportFile`, which only the bookmark manager page sends, from a click. Files are chosen with `gtk4::FileDialog` (the portal); test-hooks builds answer it from `PIKKO_BROWSER_TEST_OPEN_PATH` and `PIKKO_BROWSER_TEST_SAVE_PATH`.
  - `AppCall::BrowserOwn { page: OwnPage }` (opens it in a new tab after the front one; Bookmarks from a private window opens in a normal window). `BookmarkOp` gains `Edit { id, title, url, folder }`, `MoveLink { id, folder, to }`, `NewFolder { parent, title }`, `RenameFolder { id, title }`, `MoveFolder { id, parent, to }`, `RemoveFolder { id }`, `ImportFirefox`, `ImportFile`, `ExportFile`, `ShowBar { show }`. `AppCall::BrowserTiles { op: TileOp }` (`Hide { origin }`, `ShowAll`). Events `browser_tiles { tiles: Vec<TileView>, private: bool }` and `browser_bookmarks { tree: Vec<BookmarkNodeView> }`; `BrowserState` gains `bar: Vec<BookmarkNodeView>` (empty while the bar is hidden).
  - The star (45d) adds to the bar and opens `BookmarkEdit` (name and folder). A bar folder opens as a list in the popover; what doesn't fit goes under "»". The bar's items and the manager's tree can be dragged to sort them.
  - The new tab page's root and the bookmark manager's root carry `data-pap-see-only`; the tiles carry `data-pap-omit`.
  - Copy: the new tab page: "Sites you visit often will show here."; a tile's menu: "Remove"; a private window's new tab page: "This is a private window. Nothing you do here is kept, and the assistant can't see it." The manager: "Bookmarks", the roots "Bookmarks bar" and "Other bookmarks", the buttons "New folder", "Import from Firefox", "Import from a file", "Save to a file". The results: "Brought in <n> bookmarks. <m> were already here." and "No Firefox bookmarks were found." Deleting a folder: "Delete “<name>” and the <n> bookmarks in it?" with "Delete" and "Cancel". The main menu: "Bookmarks" opens the manager; "Show bookmarks bar".

- [ ] **Step 1: Failing tests:**
  - core: `own_addresses_are_exact` (`plutos://newtab` and `PLUTOS://NewTab` give `NewTab`; `plutos://newtab/x`, `plutos://newtab?q=1`, `plutos://newtab#a`, `plutos:newtab`, `plutos://user@newtab`, `pikko://app/browser/` give `None`); `typed_own_address_opens_own_page` (`classify("plutos://bookmarks")` is `Input::Own(Bookmarks)`); `history_never_records_own_pages`; `tiles_are_one_per_site_most_visited_first`; `hidden_tile_stays_hidden`; `clearing_history_empties_tiles`; `prefs_written_atomically`; `unknown_prefs_fields_survive_a_save`; `version_1_bookmarks_move_into_the_bar` (45c's fixture file: same addresses, titles and order); `folders_nest_and_keep_order`; `folder_cannot_move_into_itself` (into itself and into its grandchild: `IntoItself`, tree unchanged); `roots_cannot_be_removed_or_renamed`; `removing_a_folder_removes_its_bookmarks` (and they stop being suggested); `bookmarks_html_round_trip` (export, then import into an empty store: the same tree); `chrome_export_imports_with_bar` (`chrome.html`'s toolbar folder lands in the bar); `javascript_bookmarklets_are_dropped` (`javascript:`, `data:`, `file:` and `place:` links: none added, `dropped` counts 4); `hostile_html_is_text_only` (`hostile.html` with `<script>`, `<iframe>`, `onload=`, entities and 100,000 nested folders: no panic, no script text in any title, depth capped at 16); `import_caps_links_and_size` (10,001 links: 10,000 added; a 17 MB file: `TooBig`); `export_escapes_titles` (a title `<script>x</script>` is written `&lt;script&gt;x&lt;/script&gt;`); `firefox_profiles_found_in_deb_and_snap_homes` (both, the `installs.ini` default first); `firefox_bookmarks_read_from_a_copy` (the fixture `places.sqlite` held under an exclusive lock still imports, and `scratch` is empty after); `only_listed_firefox_files_are_opened` (`open_profile_file` with `logins.json`, `key4.db`, `cookies.sqlite`, `formhistory.sqlite` or `../places.sqlite` is `Err(NotAllowed)`); `firefox_import_brings_no_history` (50 visited, unbookmarked places: none imported, the browser's `history.sqlite` unchanged); `duplicates_are_counted_not_added`.
  - cc: `new_tab_shows_top_sites_from_history` (after visits to 3 local sites, the new tab page lists them, most visited first); `new_tab_page_fetches_nothing` (the test-hooks proxy counts 0 requests while the page shows, and for 5 seconds after); `own_pages_unreachable_from_a_page` (a link, `location = …`, `window.open` and an iframe to `plutos://bookmarks` and `pikko://app/browser/`: nothing opens, the front tab's address is unchanged, no own view is made); `own_page_and_web_page_never_share_a_view` (typing an address in a bookmarks tab gives a view whose `WebContext` is the page context's, not the chrome's); `private_new_tab_has_no_tiles`; `bookmarks_bar_opens_a_folder_in_the_popover`; `firefox_profile_untouched_until_the_click` (`inotifywait -m -r -e open,access` on the fixture home: no event from start, opening the manager and 10 idle seconds; after "Import from Firefox", only the four `FIREFOX_FILES` names appear); `import_from_a_file_through_the_dialog`; `export_writes_where_chosen`; `imported_file_never_loaded_in_a_view` (`hostile.html` with a script that would call the local server: the proxy counts 0).
  - UI `browser-start.spec.ts`: tiles and "Remove", the empty and private copy, the bar and "»", the manager's tree with drag to sort, the delete-folder question, the import buttons and result copy, `data-pap-see-only` on both roots and `data-pap-omit` on the tiles.
- [ ] **Step 2: Run:** `BOX 'DESK pikko-browser-core && DESK pikko-app-bridge browser && CC browser_start && UI browser-start.spec.ts'`. Expected: FAIL.
- [ ] **Step 3: Implement.** Import nothing else from Firefox, even where it would be easy.
- [ ] **Step 4: Run** the same, plus `CC browser_tools` and `UI browser-menu.spec.ts` (45d's star and list still work). Expected: PASS.
- [ ] **Step 5: Commit:** "Plutos Browser: the new tab page, the bookmarks bar, folders and import".

### Task 45q: Settings and history pages

A history page with search, by day, where one visit can be removed. Clear the last hour, the last day or everything, and choose what. Settings: search engine, what opens at start, download folder, page text size, site permissions in one list, and "Make default". What this site may do and what it keeps, from the lock icon. Save a page as a file or a PDF.

**Files:**
- Modify: `desktop/apps/browser-core/src/{history.rs,own.rs,prefs.rs,permissions.rs,zoom.rs,session.rs}`; create `desktop/apps/browser-core/src/{clear.rs,siteinfo.rs,start.rs}`.
- Create: `desktop/apps/browser/src/{clear.rs,settings.rs,siteinfo.rs,save.rs,default.rs}`; modify `restore.rs` (the start setting), `views.rs` (text size), `downloads.rs` (the folder from `Prefs`), `bridge.rs`, `popover.rs` (`Popover::SiteInfo`).
- Create: `desktop/ui/src/apps/browser/own/{history,settings}/index.tsx` (add both to `subpages`), the clear dialog inside the history page, popover page `SiteInfo.tsx`; modify `AddressBar.tsx` (the lock icon opens site info), `Menu.tsx`.
- Test: new cases in `desktop/apps/browser-core/tests/{history,prefs,permissions,zoom,session}.rs`, `tests/{clear,siteinfo,start}.rs`, `desktop/apps/browser/tests/default.rs`, `desktop/docker/cc-tests/t_browser_pages.sh`, `desktop/ui/tests/browser-pages.spec.ts`.

**Interfaces:**
- Consumes: `OwnPage`, `OwnView`, `Prefs`, `PrefsFile` (45p); `History`, `ENGINES`, `PageTabs::clear_history` (45c); `SavedSession` version 2 (45n); `Downloads`, `ZoomStore`, `Permissions`, `Permission`, `PopoverView` (45d); `Origin` (45b).
- Produces:
  - History version 2: a table `visit_log (id INTEGER PRIMARY KEY, url TEXT NOT NULL, title TEXT NOT NULL, at_ms INTEGER NOT NULL)` with an index on `at_ms`; `PRAGMA user_version = 2`; the migration writes one log row per `visits` row at its `last_ms`. `pub struct VisitId(pub i64)`; `pub struct VisitAt { pub id: VisitId, pub url: String, pub title: String, pub at_ms: i64 }`; `History::between(from_ms: i64, to_ms: i64, limit: usize) -> Vec<VisitAt>` (newest first), `search(text: &str, limit: usize) -> Vec<VisitAt>`, `remove_visit(VisitId)` (lowers the address's count; at 0 its `visits` row goes, so it is no longer suggested or a tile), `clear_between(from_ms, to_ms)` (both tables, with `secure_delete`). `visit` writes both tables.
  - `clear.rs` (core): `pub enum ClearRange { LastHour, LastDay, Everything }`; `ClearRange::start(self, now_ms: i64) -> Option<i64>`; `pub struct ClearWhat { pub history: bool, pub downloads: bool, pub cookies: bool, pub cache: bool, pub site_settings: bool }` (`Default`: history, cookies and cache); `ClearWhat::valid(&self, range: ClearRange) -> bool` (site settings only with `Everything`; nothing chosen is invalid).
  - Browser `clear.rs`: `pub fn clear(range: ClearRange, what: ClearWhat, …)`: history (`Everything` runs 45c's `clear_history`, which also forgets closed tabs and back lists; a range runs `clear_between` and forgets tabs closed in it); the downloads list (45d's `Clear`; the files stay); cookies and site data (`WebsiteDataManager::clear` with cookies, local and session storage, IndexedDB, service workers and DOM cache, for the range's time span); cache (disk and memory cache); site settings (`ZoomStore::clear`, `Permissions::clear`). Never the private session, saved passwords, bookmarks or HSTS.
  - `prefs.rs` gains `engine: Option<String>` (moved from 45c's `search-engine` file once, then that file is removed), `start: StartWith`, `download_dir: Option<PathBuf>` (`None`: the XDG download folder), `text_size: TextSize`. `pub enum StartWith { Continue, NewTab, Pages(Vec<String>) }` (`Continue` by default; `Pages` at most 20, http and https only); `pub enum TextSize { Small, Medium, Large, VeryLarge }` with `font_px(self) -> u32` (12, 16, 20, 24; `Medium` by default).
  - `SavedSession.clean_exit: bool` (`serde(default)`, so a missing field means a crash); written true only on a normal quit. `start.rs`: `pub enum StartPlan { Restore, NewTab, Pages(Vec<String>) }`; `pub fn start_plan(start: &StartWith, saved: Option<&SavedSession>) -> StartPlan`: after a crash or an update restart, always `Restore`.
  - `Permissions::all() -> Vec<SiteRule>` (`SiteRule { origin: Origin, permission: Permission, allow: bool }`), `Permissions::clear()`; `ZoomStore::all() -> Vec<(Origin, f64)>`, `ZoomStore::clear()`.
  - `siteinfo.rs` (core): `pub fn data_matches(host: &str, data_name: &str) -> bool` (equal, or a parent domain on a label boundary). Browser `siteinfo.rs`: `SiteInfo { origin, security, rules: Vec<(Permission, Option<bool>)>, zoom: f64, data_items: u32 }`, filled from 45d's stores and `WebsiteDataManager::fetch`; "Clear data for this site" removes only the matching `WebsiteData` (`WebsiteDataManager::remove`).
  - `save.rs`: `pub enum SaveKind { Page, Pdf }`; `save_page(view: &WebView, kind: SaveKind)`: `gtk4::FileDialog::save` (the title as the name, `.mhtml` or `.pdf`, the download folder first); `Page` uses `WebView::save_to_file(file, SaveMode::Mhtml)`; `Pdf` uses `webkit6::PrintOperation` with print-to-file settings and no dialog. The file is written with mode 0644 and never opened or run. Private windows may save; the file goes only where the person chose.
  - `default.rs`: `pub const OFFER_MAKE_DEFAULT: bool = false;` (45l sets it true only when D2 passes); `pub fn is_default() -> bool`; `pub fn make_default() -> Result<(), glib::Error>` (`gio::AppInfo` of `org.pikkoos.Browser.desktop`, `set_as_default_for_type` for `x-scheme-handler/http`, `x-scheme-handler/https` and `text/html`: the person's own `mimeapps.list` only, on their click).
  - `OwnPage` gains `History` (`plutos://history`) and `Settings` (`plutos://settings`); from a private window both open in a normal window. Their roots carry `data-pap-see-only`; the history list carries `data-pap-omit`.
  - `AppCall`s: `BrowserHistory { op: HistoryOp }` (`Range { before_ms, limit }` and `Search { text }` answer `Vec<HistoryRow>`; `Remove { id }`; `Open { url }`), `BrowserClear { range: ClearRange, what: ClearWhat }` (refused unless `valid`), `BrowserSettings { op: SettingsOp }` (`Get` answers `SettingsView`; `Engine { id }`, `Start { start }`, `ChooseDownloadDir`, `TextSize { size }`, `ForgetSite { origin, permission: Option<Permission> }` with `None` for zoom, `MakeDefault` refused while `OFFER_MAKE_DEFAULT` is false), `BrowserSiteInfo { op: SiteInfoOp }` (`Show`, `Permission { permission, allow: Option<bool> }`, `ClearData`, `ZoomReset`), `BrowserSave { kind: SaveKind }`. `MenuItem` gains `History`, `Settings`, `SavePage`, `ClearData`.
  - Copy: the history page: "History", "Search history", days as "Today", "Yesterday", then the local date; a row's button "Remove from history"; "Clear browsing data". The clear dialog: "Last hour", "Last 24 hours", "All time"; "Browsing history", "Download list (the files stay)", "Cookies and site data (signs you out of most sites)", "Cached pictures and files", "Site settings (all time only)"; the button "Clear". Settings: "Search engine"; "On start" with "Continue where you left off", "Open the new tab page", "Open these pages"; "Downloads" with "Save files to <folder>" and "Change"; "Text size" with "Small", "Medium", "Large", "Very large"; "Site permissions" ("No sites have permissions yet."); "Default browser" with "Make default" or "Plutos Browser is your default browser." Site info: "Connection is secure" or "Connection is not secure", "<n> cookies and site data", "Clear data for this site", and its question "Clear data for <site>? You'll be signed out of it.", "Reset zoom". Saving: "Save page as…" with "Web page, single file (.mhtml)" and "PDF".

- [ ] **Step 1: Failing tests:**
  - core: `version_1_history_keeps_its_visits` (45c's fixture: every address in the log once, at its `last_ms`, and suggestions unchanged); `each_visit_is_its_own_row`; `remove_one_visit_keeps_the_others`; `removing_the_last_visit_drops_the_suggestion`; `clear_last_hour_keeps_older_visits` (visits 30 minutes and 2 hours old: only the second stays); `clear_range_start` (`LastHour` is now minus 3,600,000; `LastDay` minus 86,400,000; `Everything` is `None`); `site_settings_only_with_everything`; `history_search_is_local_and_newest_first`; `start_restores_after_a_crash_whatever_the_setting`; `start_with_new_tab_ignores_a_clean_session`; `start_pages_are_web_only_and_capped`; `engine_moves_from_the_old_file_once`; `text_size_pixels`; `permissions_all_and_clear`; `zoom_all_and_clear`; `data_matches_on_label_boundaries` (`mail.example.com` matches `example.com`, not `ample.com` or `example.co`).
  - `desktop/apps/browser/tests/default.rs`: `make_default_writes_only_the_persons_mimeapps` (with `XDG_CONFIG_HOME` in a temporary folder: the three types point at `org.pikkoos.Browser.desktop` there, and no other file changes); `make_default_is_hidden_until_d2` (`!OFFER_MAKE_DEFAULT`, and `MakeDefault` is refused).
  - cc: `history_page_lists_by_day_and_removes_one`; `clear_last_hour_removes_a_new_cookie` (a local page sets a cookie; after the clear `document.cookie` is empty); `downloads_clear_never_deletes_files` (the finished file's bytes are the same after); `clear_this_site_keeps_other_sites_cookies`; `site_info_changes_a_permission` (location set to "Don't allow" from the lock icon: the next ask is answered no without a bar); `text_size_applies_to_open_tabs` (a page's computed `font-size` for `medium` goes from 16 px to 20 px); `download_folder_from_settings_is_used`; `save_page_writes_mhtml_where_chosen`; `save_as_pdf_writes_a_pdf` (the file starts with `%PDF-`); `saved_file_is_never_opened_or_run` (mode 0644, and no process starts under the browser after the save); `own_pages_from_private_open_in_a_normal_window`; `crash_still_restores_with_new_tab_start` (start set to the new tab page, `kill -9`, start: the tabs come back).
  - UI `browser-pages.spec.ts`: days grouped by local date with a fixed clock, search, remove, the clear dialog's boxes and "Site settings" disabled unless "All time", every Settings section and its copy, no "Make default" while it is off, the site info popover, `own_pages_are_see_only` (`data-pap-see-only` on each own page's root, `data-pap-omit` on the history list).
- [ ] **Step 2: Run:** `BOX 'DESK pikko-browser-core && DESK pikko-browser --test default && CC browser_pages && UI browser-pages.spec.ts'`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same, plus `CC browser_tabs`, `CC browser_tools` and `CC browser_start`. Expected: PASS.
- [ ] **Step 5: Commit:** "Plutos Browser: the history and settings pages, clearing, site info and saving a page".

### Task 45o: Mouse and keys

Right-click menus on links, pictures, selected text, fields and the page. Middle click and Ctrl+click open in the background. A mouse's back and forward buttons. Chrome's keyboard shortcuts on Linux. Full screen for pages and videos. Spell check in fields. Developer tools stay out until the founder picks.

**Files:**
- Create: `desktop/apps/browser-core/src/{keys.rs,context.rs,click.rs}`.
- Create: `desktop/apps/browser/src/{keys.rs,context.rs,fullscreen.rs,spell.rs}`; modify `window.rs` (45b's key controller gives way to `keys.rs`; buttons 8 and 9), `tabs.rs` (`decide-policy` uses `disposition`), `views.rs` (spell checking on the page context), `popover.rs` (`Popover::Context`).
- Create: `desktop/ui/src/apps/browser/popover/ContextMenu.tsx`, `desktop/ui/src/apps/browser/FullScreenNotice.tsx`; modify `Tabs.tsx` (a middle click closes a tab) and `BookmarksBar.tsx` (a middle click opens in the background).
- Create: `desktop/docker/web-pages/input/` (a page with a link, a picture, a video, a text field with a misspelt word and a password field; a page that takes every key; a page with its own right-click menu; a page that goes full screen and draws a fake address bar).
- Modify: `desktop/docker/rig.Dockerfile`: `hunspell-en-us`, if it is missing.
- Test: `desktop/apps/browser-core/tests/{keys,context,click}.rs`, `desktop/docker/cc-tests/t_browser_input.sh`, `desktop/ui/tests/browser-context.spec.ts`.

**Interfaces:**
- Consumes: `Windows`, `WindowKind`, `TabOp` (45n); `OwnPage`, `Prefs` (45p, 45q); `SaveKind`, `ClearRange` (45q); `PopoverView`, `Downloads`, `MenuItem`, find and zoom (45d); `open_private_window` (45e); `handoff` (45j); `search_url`, `SearchEngine` (45c).
- Produces:
  - `keys.rs` (core): `pub struct Chord { pub key: String /* GDK key name, lower case */, pub ctrl: bool, pub shift: bool, pub alt: bool }`; `pub enum Command { NewTab, NewWindow, NewPrivateWindow, CloseTab, CloseWindow, ReopenClosed, NextTab, PrevTab, TabAt(u8), LastTab, MoveTabLeft, MoveTabRight, Back, Forward, Reload, HardReload, Stop, FocusAddress, FocusSearch, Home, Find, FindNext, FindPrev, Bookmark, BookmarksBar, BookmarkManager, History, Downloads, ClearData, Print, SavePage, ZoomIn, ZoomOut, ZoomReset, FullScreen, LeaveFullScreen, SearchTabs, Menu, Quit }`; `pub const KEYS: &[(&str, Command)]`; `pub fn command_for(chord: &Chord, full_screen: bool) -> Option<Command>`; `pub fn reserved(cmd: Command) -> bool`.
  - The table: `ctrl+t` NewTab; `ctrl+n` NewWindow; `ctrl+shift+n` NewPrivateWindow; `ctrl+w`, `ctrl+f4` CloseTab; `ctrl+shift+w` CloseWindow; `ctrl+shift+t` ReopenClosed (a tab, or the last closed window when that came last); `ctrl+tab`, `ctrl+page_down` NextTab; `ctrl+shift+tab`, `ctrl+page_up` PrevTab; `ctrl+1` to `ctrl+8` TabAt; `ctrl+9` LastTab; `ctrl+shift+page_up` and `ctrl+shift+page_down` MoveTabLeft and MoveTabRight; `alt+left` Back; `alt+right` Forward; `alt+home` Home (the new tab page); `ctrl+l`, `alt+d`, `f6` FocusAddress; `ctrl+k`, `ctrl+e` FocusSearch; `f5`, `ctrl+r` Reload; `shift+f5`, `ctrl+shift+r` HardReload; `escape` Stop (LeaveFullScreen in full screen); `ctrl+f` Find; `ctrl+g`, `f3` FindNext; `ctrl+shift+g`, `shift+f3` FindPrev; `ctrl+d` Bookmark; `ctrl+shift+b` BookmarksBar; `ctrl+shift+o` BookmarkManager; `ctrl+h` History; `ctrl+j` Downloads; `ctrl+shift+delete` ClearData; `ctrl+p` Print; `ctrl+s` SavePage; `ctrl+plus`, `ctrl+equal` ZoomIn; `ctrl+minus` ZoomOut; `ctrl+0` ZoomReset; `f11` FullScreen; `ctrl+shift+a` SearchTabs; `alt+f`, `alt+e`, `f10` Menu; `ctrl+shift+q` Quit. `f12`, `ctrl+shift+i`, `ctrl+shift+j`, `ctrl+shift+c` and `ctrl+u` give `None`.
  - Reserved, caught in the capture phase before the page: NewTab, NewWindow, NewPrivateWindow, CloseTab, CloseWindow, ReopenClosed, NextTab, PrevTab, TabAt, LastTab, Quit, LeaveFullScreen. The rest run only when the page's view didn't handle the key (bubble phase).
  - `click.rs`: `pub enum Disposition { Current, BackgroundTab, ForegroundTab, NewWindow }`; `pub fn disposition(button: u32, ctrl: bool, shift: bool) -> Disposition` (middle or Ctrl: background tab; with Shift as well: a tab in front; Shift alone: a new window). A new window or tab from a private window is private.
  - `context.rs` (core): `pub struct Hit { pub link: Option<String>, pub image: Option<String>, pub media: Option<Media>, pub editable: bool, pub password: bool, pub selection: Option<String>, pub can_back: bool, pub can_forward: bool, pub spelling: Vec<String> }`; `pub enum Item { OpenLinkInNewTab, OpenLinkInNewWindow, OpenLinkInPrivateWindow, OpenLinkInFirefox, SaveLinkAs, CopyLinkAddress, OpenImageInNewTab, SaveImageAs, CopyImage, CopyImageAddress, PlayPause, MuteMedia, Loop, ShowControls, MediaFullScreen, SaveMediaAs, CopyMediaAddress, Undo, Redo, Cut, Copy, Paste, PastePlain, SelectAll, SearchFor, Spelling(usize), AddToDictionary, Back, Forward, Reload, SavePage, Print, Reader, OpenInFirefox, Separator }`; `pub fn items(hit: &Hit, private: bool) -> Vec<Item>`; `pub fn label(item: &Item, hit: &Hit, engine: &SearchEngine) -> String`. A password field gets no Cut or Copy. A private window gets no `OpenLinkInPrivateWindow` (its new windows are private already). Only http and https links get link items; other schemes get "Copy link address" only.
  - Browser `context.rs`: on `context-menu`, builds a `Hit` from the `HitTestResult` and the menu's stock items (spelling guesses, and the `gio::Action` of each stock item kept), reads a selection in the script world `plutos-context` (`getSelection().toString()`, at most 8,192 characters), returns `true`, and opens `Popover::Context` at the click. A page that cancels `contextmenu` keeps its own menu, as in Chrome. "Save … as" goes through 45d's downloads (`WebView::download_uri`). "Search <engine> for …" opens a new tab with `search_url` on the click; nothing is sent before.
  - `AppCall::BrowserContext { item: u32 }` (an index into the menu on show; any other number is refused).
  - `fullscreen.rs`: `enter-fullscreen` makes the window full screen, hides the chrome and gives the page the whole window; the chrome shows `FullScreenNotice` for 4 seconds in its own view above the page, never in it. F11 is the browser's own full screen: the chrome hides and slides back when the pointer touches the top edge. `leave-fullscreen`, Esc and F11 always leave. `BrowserState` gains `full_screen: Option<FullScreenView { page: bool, site: String }>`. A private window stays `PRIVATE_APP_ID` in full screen.
  - Buttons 8 and 9 (`gtk4::GestureClick`, capture phase on the window) are Back and Forward.
  - `spell.rs`: `pub fn spell_languages(names: &[String]) -> Vec<String>` (from `glib::language_names()`: drop `C`, `POSIX`, encodings and modifiers; keep `ll_CC` and `ll`; no repeats; at most 4); the page context gets `set_spell_checking_enabled(true)` and those languages.
  - In the popover, "Open link in private window" and "New private window" carry `data-pap-omit`, and no verb opens them.
  - Copy: links: "Open link in new tab", "Open link in new window", "Open link in private window", "Open link in Firefox", "Save link as…", "Copy link address". Pictures: "Open image in new tab", "Save image as…", "Copy image", "Copy image address". Video and sound: "Play" / "Pause", "Mute" / "Unmute", "Loop", "Show controls", "Full screen", "Save video as…", "Copy video address". Selection: "Copy", "Search <engine> for “<first 32 characters>…”", "Print…". Fields: "Undo", "Redo", "Cut", "Copy", "Paste", "Paste as plain text", "Select all", the spelling guesses, "Add to dictionary". The page: "Back", "Forward", "Reload", "Save page as…", "Print…", "Reader view", "Open in Firefox". Full screen: "<site> is full screen. Press Esc to leave." and "Press F11 to leave full screen."

- [ ] **Step 1: Failing tests:**
  - core: `chrome_linux_shortcuts_map_to_commands` (every row of the table, both ways where a command has two chords); `reserved_keys_are_the_browsers_own`; `developer_keys_do_nothing`; `escape_leaves_full_screen_only_in_full_screen`; `ctrl_digit_picks_a_tab_and_9_is_the_last`; `middle_and_ctrl_click_open_in_the_background`; `ctrl_shift_click_opens_in_front`; `shift_click_opens_a_window`; `link_menu_items`, `image_menu_items`, `media_menu_items`, `selection_menu_items`, `field_menu_items`, `page_menu_items` (each list in order); `password_field_offers_no_cut_or_copy`; `private_window_offers_no_private_link_item`; `javascript_link_gets_only_copy`; `search_label_is_cut_at_32_characters`; `spell_languages_follow_the_system` (`["ta_IN.UTF-8", "en_GB@euro", "en_GB", "C"]` gives `["ta_IN", "en_GB"]`).
  - cc: `right_click_menu_is_not_in_the_page` (the menu is drawn in the popover view; the page's DOM has no new node); `page_can_replace_the_menu_with_its_own`; `inspect_element_never_offered` (a test-hooks build with developer extras on: no such item); `save_link_as_goes_through_downloads`; `copy_link_address_puts_only_the_address_on_the_clipboard`; `spelling_guess_replaces_the_word`; `middle_click_opens_a_background_tab`; `mouse_back_button_goes_back`; `page_script_keys_never_reach_the_browser` (a page dispatching a synthetic Ctrl+T, Ctrl+W and F11 changes nothing); `ctrl_t_works_while_the_page_eats_keys` (the key-eating page has focus: Ctrl+T opens a tab and Ctrl+W closes it; Ctrl+F reaches the page); `full_screen_notice_drawn_by_chrome` (the notice names the site from the view's address, not the page's fake bar, and is in the chrome view); `esc_always_leaves_full_screen` (the page cancels every Esc: one press still leaves); `video_full_screen_and_back`; `private_window_in_full_screen_stays_hidden` (its app id is unchanged, and `pikko pap dump` shows one hidden window); `private_window_items_omitted_from_tree` (the popover's tree has no private-window item).
  - UI `browser-context.spec.ts`: each menu kind, arrow keys and Esc in the menu, the notice copy and its 4 seconds, a middle click on a tab closes it.
- [ ] **Step 2: Run:** `BOX 'DESK pikko-browser-core && CC browser_input && UI browser-context.spec.ts'`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same, plus `CC browser_window`, `CC browser_windows` and `CC browser_tools` (45b's, 45n's and 45d's keys and menus). Expected: PASS.
- [ ] **Step 5: Commit:** "Plutos Browser: right-click menus, keyboard shortcuts, full screen and spell check".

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

- [ ] **Step 1: Failing tests:** `browser_layout_puts_each_tab_under_its_own_tab_node`, `site_from_view_not_frame` (a page frame with `site` is refused; the stamped site stays), `frame_naming_a_site_refused`, `bounds_offset_into_window`, `undecided_or_denied_tab_is_one_document_without_title`, `script_only_while_observed_front_allowed` (the 8 combinations of `should_inject`); cc `page_cannot_see_pap_world` (the page's own script finds no PAP globals or handler, and can't post to it), `chrome_keys_and_verbs_reach_the_helper`, `only_the_front_tab_has_a_tree`, `no_page_script_while_unobserved`, `old_ids_refused_after_navigation` (a press on a node from before the tab navigated answers "I can't find that on screen." and nothing is clicked), `private_window_has_no_scene` (the probe consumer sees no `scene_added` for it), `browser_is_builtin` (its window is read with no first-use question), `moved_tab_leaves_its_old_scene` (45n: a tab moved to another window is no longer a source of the first window's surface), `own_page_is_read_see_only_without_a_site` (45p, 45q: an own page is read as part of the chrome, with no `Node.site`, every node `SEE_ONLY`, and no tile or history row in the tree); `CC pap_frames` case `tree_never_ahead_of_picture_on_a_page` (200 changes on a page: the committed tree never names text the picture doesn't show yet); `UI browser-pap.spec.ts` (keys and verbs on the chrome).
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
  - Verbs: `browser.open {url, new_tab}` (change, undo `app`); `browser.download {link}` (change, undo `files`); `browser.print` (send, no undo, asks); `browser.open_in_firefox` (change, no undo). No verb fills or reads a password, opens a private window or changes a site's rights. `browser.open` takes an own page's address (45p, 45q) as `read`: it opens the page, and nothing on it can be changed.
  - `pub fn judge_open(url: &str, request_words: &str, marked_site: Option<&Site>, rights: &dyn SiteRights) -> OpenVerdict` in `rules.rs`; `pub enum OpenVerdict { Go, Ask(String), Refuse(String) }`. Refuse a site without `see`; ask after the session is marked for an address on another site; ask for a query not found word for word in `request_words`.
  - `pub struct SendNet`: `arm(tab: TabId, approved: Risk)` on each invoke, `disarm(tab)` when the step's result is in; `on_submit(tab) -> Decision` and `on_navigation(tab, method: &str, from: &Origin, to: &Origin) -> Decision` (`submit-form` and `decide-policy`). While armed below `send`, a form submission, a POST, or a top-level navigation to another site is stopped and the step answers "The page tried to send something; I stopped it."
  - agentd: a `spend` step on a site raises its question with `computer_only = true`, and its details end with the line "Approve this on your computer.", so a phone shows it with no change to the phone app. An `Approve` with `from_phone = true` for it is refused with those words, and the question stays.

- [ ] **Step 1: Failing tests:** `open_refused_for_a_site_without_see`, `open_with_query_after_marked_asks`, `open_query_from_the_request_does_not_ask`, `open_on_the_same_site_after_marked_does_not_ask`, `print_always_asks`, `open_own_page_is_read`, `no_verb_reaches_passwords_or_private`, `approved_risk_is_set_by_the_helper_only`, `site_spend_needs_the_computer`, `phone_approve_is_marked_from_phone`, `send_and_delete_on_a_site_can_be_approved_on_the_phone`, `send_on_a_site_hands_over_until_task_36` (until Task 36's crop exists); cc `post_during_change_step_stopped`, `navigation_to_another_site_during_a_change_step_stopped`, `submit_during_approved_send_goes_through`, `person_typing_is_never_stopped` (the net is armed only during a step), `invoke_after_the_tab_changed_site_is_refused` (the tab moves between judging and the press: refused, nothing pressed), `open_in_firefox_from_the_assistant_hands_only_the_address`.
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
- Modify: `os/image/packages.list`: `gstreamer1.0-libav` (D3); `hunspell-en-us` for 45o's spell check, if `IMG packages` shows it missing.
- Modify: `desktop/apps/data/pikko-mimeapps.list` (D2): `x-scheme-handler/http`, `https` and `text/html` go to `org.pikkoos.Browser.desktop` only if 45k counted 45 or more of 50; otherwise Firefox stays, and the founder is told the count.
- Modify, only with that same pass: `desktop/apps/browser/src/default.rs` (45q): `OFFER_MAKE_DEFAULT = true`, so Settings shows "Make default".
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
  | The founder's request of 18 December: a second window, the tab menu, dragging tabs, tab search, groups | 45n |
  | Right-click menus, middle click, mouse buttons, Chrome's keys, full screen, spell check | 45o |
  | New tab page, bookmarks bar and folders, import and export | 45p |
  | History page, clearing, settings, site info, saving a page, "Make default" | 45q (and 45l for D2) |
  | Developer tools, sync, addresses, translation, picture in picture, sites as apps | not in this plan (the founder's to pick) |

- **Step scan:** every step names its test functions, files, signatures or fixed copy; no step says "handle" or "as needed".
- **Type consistency:** `Origin` (45b) for storage, `Site` (44a) for PAP; `TabId`, `TabState` (45c, 45f) used by 45g; `AllowedSites` (45g) implemented by `SiteList` (45h); `Bookmarks` (45c) used by 45d; `Invoke.approved_risk` (45m) used by `SendNet::arm`. `Windows`, `WindowKind` and the tab menu's `TabOp`s (45n) used by 45o; `OwnPage`, `OwnView`, `Prefs` (45p) extended by 45q and used by 45o; `SaveKind`, `ClearRange` (45q) used by 45o's keys and menus; `TabId`, `WindowId`, `TabPage.{pinned, muted, group}` and the versioned `SavedSession` are 45c's as built on `browser-45c`.
- **Branches checked while writing 45n-45q:** `browser-45b`, `browser-45c` (process-unique `TabId`, `WindowId`, `TabPage` flags, `SESSION_VERSION = 1`, `BrowserState.window`) and `browser-45d` (`BookmarkOp`, `MenuItem`, `Popover`, `BrowserTools`). 45d carries a stand-in `Bookmarks`; 45c's replaces it when the branches meet, and 45p builds on 45c's.
- **Review Focus:** each line's tests are in the owning task's Step 1.
- **Proportion:** the plan is about twice the design's length, with no function bodies.
