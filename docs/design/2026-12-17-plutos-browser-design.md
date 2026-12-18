# Plutos Browser

Status: **approved by the founder, 17 December 2026, with every recommendation in the decisions table (D1-D7 and the change to Task 44).** · 17 December 2026
Builds on: the PAP spec (`2026-12-15-plutos-agent-protocol.md`), its plan
(`docs/superpowers/plans/2026-12-15-plutos-agent-protocol.md`), and the
approved design for other people's web apps (`2026-12-17-pap-for-web-apps.md`,
branch `pap-web-outside`). This design keeps that one's trust rules
(sections 6.1-6.7). It replaces that design's route: the Firefox add-on, its
native host and the helper's browser socket.

The founder's pick today: our own browser on **WebKitGTK**. Firefox stays
installed for sites that need it. Plutos Browser is where the assistant works
on the web.

## Decisions at a glance

| # | Question | Recommendation | Who decides |
|---|---|---|---|
| 1 | Engine | WebKitGTK from Ubuntu's packages, never patched | Decided (founder, today) |
| 2 | The browser's own buttons | A Plutos web app, like Notes or Office. Pages sit in native views beside it | Engineering (section 7) |
| 3 | How pages reach the assistant | The browser is the PAP provider for its windows, over `plutos_agent_v1`. No add-on, no new socket | Engineering (section 7) |
| 4 | Rights | Per exact site (Task 44a), checked by the helper. One additive event tells the browser which sites to read | Engineering (section 7) |
| 5 | Saved passwords | In the system keyring. Filled only by a person's click, never by the assistant | **Founder** (D1) |
| 6 | The person's default browser | Firefox until the site check passes. The assistant always uses Plutos Browser | **Founder** (D2) |
| 7 | H.264 and AAC video | Add `gstreamer1.0-libav` to the image | **Founder** (D3) |
| 8 | Search engine | Asked during first run, with a non-tracking engine preselected | **Founder** (D4) |
| 9 | Tracker blocking | On by default. Ads are not blocked in v1 | **Founder** (D5) |
| 10 | "Spend" from the phone | Send and delete can be approved on the phone. Spend on a website only at the computer in v1 | **Founder** (D6) |
| 11 | Task 44 | 44a, 44e, 44f and 44i stay. 44b, 44c and 44d go. 44g and 44h change | Founder, with this design |

## 1. What a person gets

| Feature | First version | Later |
|---|---|---|
| Tabs, address bar, search | Yes. Suggestions come from your own history and bookmarks only, so nothing is sent while you type | Tab groups. Search suggestions as a switch |
| Bookmarks, history | Yes, kept on this computer, and cleared from the menu | Import from Firefox, sync |
| Downloads | Yes, to `~/Downloads`, with a list | |
| Private windows | Yes. Nothing is stored, and the assistant can never see them | |
| Saved passwords | Yes, if D1 is approved, in the system keyring | Passkeys (WebKitGTK support unconfirmed) |
| Tracker blocking | Yes (D5) | Ad blocking as a switch |
| Reader view | Yes, with Mozilla's Readability library (Apache-2.0) bundled | |
| Printing, zoom per site, find in page | Yes | |
| PDF files | They open in Plutos's Viewer | Shown in the browser |
| Camera, location, notifications | Asked per site, and remembered | |
| Extensions | No. The API is experimental and off in Ubuntu's build | When WebKitGTK turns it on |
| Open in Firefox | Yes (section 4) | |
| Tabs restored after a crash | Yes | |

## 2. How PAP is built in

```
 pikko-browser (our process: tabs, rights, PAP; not sandboxed)
 ├── chrome view: pikko://app/browser/ (Plutos web UI, pap-web as today)
 ├── tab view ── WebKit web process (sandboxed): the page
 │               └── pap-web with the "outside" rules, in its own script world
 └── PapSurface (web-host) ── WaylandCarrier ── ring ──▶ pikko-input-helper ──▶ agentd
                                         ▲
               pikko-labwc: plutos_agent_v1 (who may read; routes invokes)
```

### 2.1 The browser is the provider

- **One scene per window.** GTK draws a window, chrome and pages together,
  into one Wayland surface. So the browser uses Task 23's route unchanged:
  `PapSurface` and `WaylandCarrier`, already written on `pap-stage3`.
- **Several sources per window.** Office already puts a window and its tabs
  under one surface (`PapSurface::with_tabs`). The browser does the same:
  - source 0 is the chrome, with keys and verbs;
  - each awake tab is a source under a `Tab` node, with a `Document` node
    below it.
- **The site comes from the browser, never from the page.** The browser
  stamps it on the `Document` node from the view's own address, using
  `Site::from_url` (Task 44a). Any frame that names a site is refused.
- **Bounds.** A page's bounds are relative to its own view, so the browser
  adds the view's place in the window. Office didn't need this.
- **Nothing new to guard.** Pages arrive the way every built-in app's tree
  arrives: on the ring, with invokes routed by the compositor. So Tasks 44b,
  44c and 44d are no longer needed.

### 2.2 How a page's tree is built

- The browser injects `pap-web`, with Task 44e's `outside: true` rules, only
  when all three hold:
  - the tab is the front tab;
  - someone is observing the window;
  - the site is allowed.
- It is added with
  [`webkit_user_script_new_for_world`](https://webkitgtk.org/reference/webkitgtk/stable/ctor.UserScript.new_for_world.html)
  in a named world, `plutos-pap`. The page's scripts can't see it.
- Its message handler is registered for that world alone. This is allowed by
  [`register_script_message_handler`](https://webkitgtk.org/reference/webkitgtk/stable/method.UserContentManager.register_script_message_handler.html).
- `PapSurface` checks every frame, as it does for our own apps: seqs, ids,
  sizes and secure values.
- **One open item: matching a tree to its picture.** `WaylandCarrier` does
  this by having the page paint one almost clear pixel. Someone else's page
  would notice that. So for pages the browser waits two animation frames and
  one round of GTK's frame clock, and paints nothing. Task 45g proves a tree is
  never ahead of its picture.
- **The bridge stays.** WebKitGTK still publishes AT-SPI. Under Task 16's
  precedence, the helper uses it only when the browser's own source is
  missing.

### 2.3 Keys and verbs for the browser's own buttons

The keys are `browser.address`, `browser.back`, `browser.forward`,
`browser.reload` and `browser.tab.<n>`.

| Verb | Risk | Undo |
|---|---|---|
| `browser.open {url, new_tab}` | change, with the rules below | app (back) |
| `browser.new_tab`, `browser.close_tab {tab}` | change | app (reopen) |
| `browser.switch_tab`, `browser.find {text}`, `browser.reader` | read | |
| `browser.zoom {level}`, `browser.bookmark` | change | app |
| `browser.download {link}` | change | files |
| `browser.print` | send | none, so it asks |
| `browser.open_in_firefox` | change | none |

- **What has no verb at all:** filling or reading a password, opening a
  private window, and changing a site's rights.
- **Why `browser.open` has extra rules.** An address can carry data away,
  such as `attacker.example/?q=<secret>`. So:
  - it is checked against the site rights;
  - after the session is marked (rule 6.2), it asks first for an address on
    another site;
  - it also asks first for an address with a query that doesn't come from the
    person's own words.

### 2.4 Rights per site, and asking first

- **Rights stay per exact site,** with Task 44a's store, question and
  Settings page. Two locks apply: the browser's own rights, then the site's.
- **The browser needs to know which sites to read.** Today a provider hears
  only `observed(bool)`. We add an additive event,
  `plutos_agent_scene_v1.sites(array)`, in interface version 2:
  - the shell, the only writer of rights, sends it;
  - pikko-labwc passes it on without reading it;
  - the browser uses it only to avoid reading pages it shouldn't.
- **The helper stays the gate.** It drops a document without `see` and
  refuses invokes without `act`, whatever the browser sends.
- **Before the person answers,** a tab is handled like an undecided app in
  Task 24. After a no, it is one hidden node with no title.
- **Send, delete and spend** are judged as in Task 44f. The page's risk word
  can only raise the risk, a submit button counts as send, and typing asks.
- **The send net, which an add-on couldn't have.** During an assistant step,
  WebKit tells the browser about form submissions and posting navigations
  ([`submit-form`](https://webkitgtk.org/reference/webkitgtk/stable/signal.WebView.submit-form.html),
  `decide-policy`). If the step was approved below `send`, the browser stops
  them: "The page tried to send something; I stopped it."
  - This catches honest pages we misjudged.
  - It can't see a hostile page's background requests. No public API shows
    them. So rule 6.2's session mark stays.
- **Approval cards** are the shell's. For send, delete and spend they show the
  site name and the button's real pixels (Task 36).

## 3. Security

### 3.1 Processes and the sandbox

- **One web process per tab.** The webkitgtk-6.0 API has only this model. On
  GTK 4 a tab always gets a new process when it moves to another site
  (`setProcessSwapsOnNavigation(true)`,
  [WebKitWebContext.cpp](https://github.com/WebKit/WebKit/blob/main/Source/WebKit/UIProcess/API/glib/WebKitWebContext.cpp)).
  Each session has its own network process.
- **Frames from other sites share the page's process.** WebKit's site
  isolation works on Apple's platforms
  ([design notes](https://docs.webkit.org/Deep%20Dive/SiteIsolation.html)).
  For GTK, the maintainers were "interested", with the effort unknown
  ([webkit-dev, July 2025](https://lists.webkit.org/pipermail/webkit-dev/2025-July/032780.html)).
  We found no sign that it has shipped on GTK (unconfirmed for 2.54). This is
  the biggest gap against Chromium and Firefox.
- **The sandbox is always on in the 6.0 API.** The context calls
  `setSandboxEnabled(true)` (same file). It is bubblewrap with namespaces, a
  seccomp filter and a D-Bus proxy. It is skipped only:
  - inside Flatpak or Snap;
  - in a container where `bwrap` fails
    ([Sandbox.cpp](https://github.com/WebKit/WebKit/blob/main/Source/WTF/wtf/glib/Sandbox.cpp));
  - when `WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS` is set
    ([WebProcessPoolGLib.cpp](https://github.com/WebKit/WebKit/blob/main/Source/WebKit/UIProcess/glib/WebProcessPoolGLib.cpp)).
- **Ubuntu builds the sandbox in.** We read the `debian/rules` and
  `debian/control` of 26.04's `webkit2gtk 2.52.6-0ubuntu0.26.04.2`
  ([package](https://launchpad.net/ubuntu/+source/webkit2gtk/2.52.6-0ubuntu0.26.04.2)).
  It sets `-DENABLE_BUBBLEWRAP_SANDBOX=ON` and depends on `bubblewrap` and
  `xdg-dbus-proxy`.
- **Unconfirmed: will Ubuntu's namespace limit block it?** Ubuntu limits
  unprivileged user namespaces with AppArmor
  ([explainer](https://discourse.ubuntu.com/t/understanding-apparmor-user-namespace-restriction/58007)).
  Our rig needed a profile on 24.04 (`desktop/docker/rig-run.sh`). Whether
  26.04 lets bubblewrap through out of the box is not confirmed.
  - Task 45a checks it on the reference laptop.
  - If it is blocked, Plutos ships a profile that lets only `bwrap` create
    namespaces, as Ubuntu advises. It never lifts the limit for the whole
    system.
- **No sandbox, no web pages.** At start, the browser removes the
  disable-sandbox and inspector variables, as `web-host` already does for the
  inspector. It then checks its first web process for its own pid namespace
  and `Seccomp: 2`. If either is missing, it shows "This computer can't run
  web pages safely" and offers Firefox.

### 3.2 Updates

- **Ubuntu's security updates bring WebKitGTK,** including new series on an
  LTS release. 24.04 shipped with 2.44 and now has 2.52.6, the same as 26.04
  ([Launchpad](https://launchpad.net/ubuntu/+source/webkit2gtk)).
- **The library's ABI is stable,** so our binary needs no rebuild.
- **Restarting after an update.** A running browser keeps the old library
  loaded. After an update it says "Restart to finish an update". It restarts
  by itself when idle, and restores its tabs.
- `--doctor` prints the version, to check against
  [WebKitGTK's advisories](https://webkitgtk.org/security.html).

### 3.3 What we never do

- Patch, fork or build WebKit ourselves. Ubuntu's fixes must reach people
  unchanged.
- Turn the sandbox off, or ship the browser as a Flatpak or Snap.
- Ship the remote inspector, WebDriver or automation in a release build. They
  exist only in test-hooks builds.
- Ignore certificate errors, or let file pages reach other files or the web.
- Run our scripts in the page's own world, or load browser code from the
  network.
- Share a context or session between the chrome and the web.

### 3.4 A hostile page

| It tries | What stops it |
|---|---|
| Escaping to the system | The sandbox, one process per site, and Ubuntu's fixes |
| Touching our script | The separate world. Our script reads the page and never writes to it |
| Posing as another site | The site comes from the browser's view, not from any frame |
| Sending a fake tree, even from a taken-over web process | It can lie only about its own tab, like any lying page, so rules 6.2-6.3 apply. The chrome, other tabs, the keyring and the ring live in the browser process |
| Drawing a fake approval | Cards are the shell's, above every app |
| Learning it is read | It is never told. Clicks from a program show as untrusted events (6.6) |
| Hiding orders in text | Rule 6.2: only visible text is read, it is fenced, and the session is marked |

### 3.5 Private windows and passwords

- **Private windows** use their own throwaway session, and nothing is written
  to disk. They open under the app id `org.pikkoos.Browser.Private`:
  - that id is on the built-in NeverShow list;
  - so the compositor never hands over a ring, and the helper hides the window
    whole, in any language;
  - no PAP source is ever made in them.

  This fixes finding 2 of the web design for our browser.
- **Password and one-time code fields** are secure nodes. Their value is
  never sent, and `set_value` on them is refused. Card fields follow Task 44e.
- **Saved passwords (D1)** stay in the system keyring, which is already
  NeverShow.
  - Only the browser process reads them.
  - They are filled only after a person clicks a suggestion drawn outside the
    page, like `web-host`'s password slot.
  - Sign-in steps are handed to the person.

## 4. Site compatibility

These rows are checked against WebKitGTK 2.52.6, the version in Ubuntu 26.04
([OptionsGTK.cmake](https://github.com/WebKit/WebKit/blob/webkitgtk-2.52.6/Source/cmake/OptionsGTK.cmake),
[WebKitFeatures.cmake](https://github.com/WebKit/WebKit/blob/webkitgtk-2.52.6/Source/cmake/WebKitFeatures.cmake)).
WebKit marks some options "experimental", and those stay off unless a build
turns them on. Ubuntu's rules turn none of them on.

| What breaks | Why | Examples |
|---|---|---|
| DRM video and music | Encrypted media is experimental and off, and WebKitGTK has no Widevine | Netflix, Disney+, Prime Video, Spotify's web player |
| Video calls | WebRTC is experimental and off. In 2.54 it is disabled while it moves to LibWebRTC ([2.54 notes](https://webkitgtk.org/2026/09/16/webkitgtk-2.54-highlights.html)) | Meet, Teams and Zoom on the web, voice in Discord |
| WebGPU | Off by default. WebGL works | Some AI and 3D demos |
| H.264 and AAC | `gstreamer1.0-libav` is only "suggested" on Ubuntu, and our image doesn't install it (D3). VP9 and Opus work | Many news and social video players |
| Google sign-in | "This browser may not be secure" was reported in 2022 ([bug 240041](https://bugs.webkit.org/show_bug.cgi?id=240041)). Status today unconfirmed | Google accounts |
| Sites that refuse browsers they don't know | We turn on WebKit's site quirks for pages. Which banks still refuse is unconfirmed | Some banks and government sites |
| Password manager add-ons | No extensions | Their desktop apps still work |

**What the browser does then:**

- **Open in Firefox** is always in the menu. It runs `firefox <url>` (or
  `--private-window` from a private window). Only the address goes. Never
  cookies, form contents, history or sign-ins. So the person signs in again in
  Firefox.
- A built-in list of sites known to need DRM or calls shows a bar: "This site
  needs features Plutos Browser doesn't have yet. Open in Firefox?" The list
  ships with the browser and is never fetched.
- The assistant offers the same button, and works in Firefox through the
  bridge, with the same site rights.
- Task 45k opens 50 common sites by script, and fills in the unconfirmed rows.

## 5. Cost on an 8 GB laptop

- **Per tab: measured in software rendering.** Each awake tab is one web
  process, plus a shared network process. Task 45f measured five busy local
  pages at 39 to 582 MB of PSS each, median 185 MB: a text article 41 MB, a
  page holding 150 MB 185 MB, a 20,000-row table 582 MB. The network process
  was 14 MB and the browser's own process 64 MB. Five tabs holding 150 MB
  each came to 1,050 MB. These figures are `pikko-mem`'s PSS from a release
  build on WebKitGTK 2.52.6, using software rendering in an 8 GB container on
  the Ubuntu test PC (`t_browser_mem.sh --report`). With a real GPU, PSS
  leaves out graphics buffers, so the reference laptop must confirm them
  (Task 45k).
- **Target:** with 5 awake tabs, the browser uses under 1.5 GB of PSS.
- **When tabs sleep:**
  - after 10 minutes in the background;
  - oldest first, when memory runs low (`/proc/pressure/memory`, or under 15%
    available);
  - beyond 6 awake tabs on 8 GB.
- **What sleep does:** the browser saves the tab's history
  ([`get_session_state`](https://webkitgtk.org/reference/webkitgtk/stable/method.WebView.get_session_state.html)),
  closes the view and frees its process. A click restores the history and
  reloads, with the note "Reloaded to save memory".
- **Never asleep:**
  - a tab whose media plays, with sound or muted;
  - a tab using the camera, microphone or screen, even in a silent call;
  - a tab sending something (an upload);
  - a tab with text entered in it (a text field or editable content), or a
    value the assistant set, since its page last loaded, so typed text is
    never lost. Keys that only scroll or act, such as space, arrows, j and k,
    don't count;
  - a page that asks before closing
    ([`try_close`](https://webkitgtk.org/reference/webkitgtk/stable/method.WebView.try_close.html));
  - the assistant's working tab, a pinned tab, and a popup with its opener.
- **Waking a page that came from a form** never sends the form again. The
  tab shows "Reload to send the form again?", and only Reload sends it.
- **A runaway tab** (ruling, 18 December 2026): each web process has a
  1,024 MB limit
  ([`MemoryPressureSettings`](https://webkitgtk.org/reference/webkitgtk/stable/struct.MemoryPressureSettings.html)).
  WebKit frees its caches only near the limit, at 0.8 and 0.9 of it, and
  never kills a page. A tab in the background that goes over the limit is
  stopped once it has been in the back for 30 seconds, and its page shows a
  Reload button. The tab the person is looking at is never stopped. If it goes
  over the limit, it shows "This page is using a lot of memory". Each page's
  memory comes from the browser's own web process extension. If that
  extension is missing, the browser says so, and WebKit kills any page at 1.5
  times the limit instead.
- **Firefox open as well** costs its own memory, which is one reason for D2.

## 6. Mac, later

The same design maps onto WKWebView:

- `WKContentWorld` for the script world;
- `WKContentRuleList`, which reads the same filter format, so the tracker
  list is shared;
- `WKWebsiteDataStore.nonPersistent()` for private windows;
- the Keychain for passwords.

The Mac has no `plutos_agent_v1` or helper, and its assistant stays on
screenshots. Tabs, history, sleep, sites and the handoff live in a pure Rust
crate (`browser-core`) and the chrome's TypeScript, so a Mac port is mostly a
new view layer. Safari stays the Mac's default. This waits for its own pick.

## 7. Approaches weighed

**The browser's own buttons.**

- **A (picked): a Plutos web app in a `pikko://` view, with each page as a
  native view placed beside it.**
  - It reuses `desktop/ui`, the look of every other app, and `web-host`'s
    native slots.
  - `pap-web` gives the chrome keys and verbs today.
  - Cost: two web stacks in a window, and menus over the page need a small
    popover view.
- **B: GTK 4 widgets, as in GNOME Web.** It feels native, but GTK has no PAP
  provider until stage 8, so the chrome would be read only through the bridge.
- **C: one view with pages in frames.** Ruled out: pages would get no process
  of their own, and most sites refuse to be framed.

**The program.**

- **A (picked): its own `pikko-browser` binary on `web-host`.** A crash spares
  the apps, and its memory is counted on its own. Task 21's built-in rule
  gains `/usr/bin/pikko-browser`.
- **B: a mode of `pikko-app`.** The app host shares one process and one
  throwaway session by design. That is right for our apps and wrong for the
  web.

**Reading a page.**

- **A (picked): `pap-web` in its own world.** It reuses Task 44e's rules, and
  the page can't touch it.
- **B: WebKit's AT-SPI through the bridge.** It is slow, with no visibility
  checks and no keys. It stays as the fallback.
- **C: a C web process extension.** The 6.0 API dropped the DOM bindings, and
  it would put more native code in the sandbox.

**Which sites to read.**

- **A (picked): the additive `sites` event.** There is one source of truth,
  and it includes grants for this session.
- **B: the browser reads `pap-rights.toml`.** It misses this-session grants.
- **C: read every site and let the helper drop the rest.** It wastes work and
  shows the helper pages nobody allowed.

**Tracker blocking.**

- **A (picked): WebKit's tracking prevention
  ([ITP](https://webkitgtk.org/reference/webkitgtk/stable/method.NetworkSession.set_itp_enabled.html))
  plus a list compiled by
  [`UserContentFilterStore`](https://webkitgtk.org/reference/webkitgtk/stable/class.UserContentFilterStore.html).**
  Which list's licence allows shipping it is unconfirmed (D5).
- **B: a filtering proxy.** Ruled out: it would have to break TLS.

## 8. Decisions only the founder can make

- **D1. Passwords.**
  - A: none in v1.
  - **B (recommended): the system keyring, filled only by a click.**
  - C: leave them to a separate password app.

  B keeps people from going back to Firefox just to sign in.
- **D2. Default browser.** Recommended: Firefox stays the default until the
  50-site check passes your bar. I suggest 45 of 50.
- **D3. H.264 and AAC.** Recommended: add `gstreamer1.0-libav`. Without it,
  many players stay blank. It carries the usual H.264 patent question.
- **D4. Search.** Recommended: ask during first run, preselect a
  non-tracking engine, and leave remote suggestions off. There is no search
  deal unless you pick one.
- **D5. Trackers.** Recommended: block trackers by default, and offer ads as
  a switch later. You approve the list after its licence is checked.
- **D6. Spend from the phone.** Recommended: only at the computer in v1,
  where the card shows real pixels.
- **D7. Firefox add-on.** Recommended: keep "Summarise this page" with the
  honest data declaration already approved. It gets no PAP provider.

## 9. Effect on the PAP plan

### 9.1 Task 44

| Part | Now | Why |
|---|---|---|
| 44a Rights per site | **Stays**, still after Task 25 | It covers every browser, Firefox included through the bridge |
| 44b `pap-page` crate | **Goes** | There is no second host. The browser uses `PapSurface` directly |
| 44c Browser socket | **Goes** | Pages come on the browser's ring |
| 44d Add-on as a provider | **Goes** | D7. The manifest fix stays, as its own small change |
| 44e Outside-page rules | **Stays** | It runs in the browser's script world |
| 44f Judging web actions | **Stays** | Task 45h adds the `browser.open` rules |
| 44g Web conformance | **Changes** | It runs through Plutos Browser, folded into 45k |
| 44h Measure | **Changes** | Plutos Browser against Firefox through the bridge, folded into 45k |
| 44i Developer page | **Stays** | "Check your page" uses Plutos Browser |

Other tasks change as well:

- Task 20 gains the `sites` event (version 2).
- Task 21 lists `/usr/bin/pikko-browser` as built-in.
- Task 36 must land before send or spend is allowed on a website.

### 9.2 Task 45, in parts

These use the plan's commands. Each part starts with its failing tests.
Parts 45a-45f need nothing from PAP and can start now. Parts 45g-45j come
after Tasks 23, 26 and 44a.

| Part | Files | Interfaces | Tests (failing first) |
|---|---|---|---|
| **45a** Sandbox check on the real laptop | `desktop/web-browser/src/doctor.rs`. An AppArmor profile only if needed | `pikko-browser --doctor`: version, sandbox, feature flags, codecs | `sandbox_on_means_own_pid_namespace_and_seccomp`, `disable_variable_is_removed`, `no_sandbox_refuses_pages`, cc `doctor_reports_sandbox_on` |
| **45b** Window, chrome, one page | `desktop/web-browser/{main,views}.rs`, `desktop/browser-core/` (pure, builds on the Mac), `desktop/ui/src/apps/browser/` | `PageViews::new(profile_dir)` with its own context and lasting session. `web_settings()`. The page area is a native slot | `pages_never_share_the_chrome_context`, `tls_error_has_no_continue`, `inspector_and_automation_off`, `UI browser-chrome.spec.ts` |
| **45c** Tabs, address bar, history | `browser-core/src/{tabs,history,omnibox}.rs` (SQLite) | `Omnibox::suggest(&str) -> Vec<Suggestion>`, local only | `words_search_addresses_open`, `suggestions_never_leave_the_computer`, `clear_history_clears_all`, `crash_restores_tabs` |
| **45d** Bookmarks, downloads, zoom, find, print, reader view | `browser-core/src/{bookmarks,downloads}.rs`, `web-browser/src/{print,reader}.rs` | | `download_lists_in_downloads`, `pdf_opens_in_viewer`, `zoom_kept_per_site`, `reader_runs_in_its_own_world` |
| **45e** Private windows and trackers | `web-browser/src/private.rs`, `browser-core/src/filters.rs`, `computer/rules.rs` (NeverShow id) | | `private_writes_nothing_to_disk`, `private_has_own_app_id`, cc `private_hidden_whole_in_tamil`, `tracker_list_compiles_and_blocks` |
| **45f** Tab sleep and memory | `browser-core/src/sleep.rs`, `web-browser/src/sleep.rs` | `SleepPolicy::next(&[TabState], Memory) -> Vec<TabId>` | `sound_and_assistant_tabs_stay_awake`, `asks_before_close_stays_awake`, `oldest_sleeps_first`, `woken_tab_keeps_history`, `runaway_tab_stopped`. Then measure and fill in section 5 |
| **45g** Chrome and pages as PAP sources | `web-host/src/pap/mod.rs` (`Layout::Browser`: site per tab, offsets), `web-browser/src/pap.rs`, chrome keys and verbs | Injection in `plutos-pap`: front tab, observed, allowed | `script_only_while_observed_front_allowed`, `site_from_view_not_frame`, `frame_naming_a_site_refused`, `bounds_offset_into_window`, `page_cannot_see_pap_world`, cc `tree_never_ahead_of_picture_on_a_page` |
| **45h** Sites, verbs, send net | `plutos-agent-v1.xml` and its labwc patch (`sites`, since 2), the shell's rights service, `web-browser/src/{sites,verbs,sendnet}.rs`, `computer/rules.rs` | `plutos_agent_scene_v1.sites(array)` | `undecided_site_not_read`, `helper_drops_site_without_see`, `post_during_change_step_stopped`, `open_with_query_after_marked_asks`, `no_verb_reaches_passwords_or_private` |
| **45i** Saved passwords (if D1 is B) | `web-browser/src/passwords.rs` (libsecret), the native suggestion slot | | `fill_needs_a_real_click`, `invoke_cannot_fill`, `password_never_in_a_frame` |
| **45j** Open in Firefox | `browser-core/src/handoff.rs`, `web-browser/src/compat.rs`, known-sites list | `handoff(url, private) -> Command` | `only_the_address_goes`, `private_goes_private`, `known_drm_site_shows_bar` |
| **45k** Conformance, 50 sites, numbers (replaces 44g, 44h) | `core/pap-conformance/src/web.rs`, `desktop/docker/web-pages/`, `desktop/docker/rig/bench/` | `pap-conformance --web <url> [--report]` | Every Task 26 scenario through the browser, `hostile_page_gets_nothing_past_the_gates`, the 50-site run, and a comparison with Firefox. The results go into sections 4 and 5, for D2 |
| **45l** Into the image | `os/image/packages.list` (plus `gstreamer1.0-libav` if D3), the default from D2 | | The image boots, and `--doctor` says the sandbox is on |

Each part commits on its own and gets its own review.
