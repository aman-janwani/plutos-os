# PAP for other people's web apps

Status: **approved by the founder, with every pick in section 11** · 17 December 2026
Builds on: `2026-12-15-plutos-agent-protocol.md` (the spec) and its plan,
`docs/plans/2026-12-15-plutos-agent-protocol.md`. This proposes a
new Task 44. Section 11 lists the decisions.

Today `pap-web` (`desktop/ui/src/lib/pap`) serves Plutos's own pages. This is
how any website could be read as a live, named list and acted on by name, when
the person allows that site.

## 1. The short version

- **A developer has to add nothing.** A page built with ordinary, accessible
  HTML works. A few attributes make it better. Named actions come from WebMCP,
  the web's own proposal for them, not from an API of ours.
- **On Plutos, the Firefox add-on carries the page.** It builds the tree inside
  the tab, only while the assistant is looking and only on a site the person
  allowed. It hands it to `pikko-browser-host`, which hands it to
  `pikko-input-helper`.
- **Every other browser keeps the way that works today:** the accessibility
  bridge, now with the same rights for each site.
- **A web page is treated as hostile.** Nothing it says can lower a risk, grant
  a right or skip a question. The helper and agentd stay the only gates. Send,
  delete and spend always ask.
- **First version:** Firefox on Plutos, top-level pages, the nine standard
  verbs, and rights per site. No page verbs, and nothing from frames that
  belong to another site.

## 2. What is there today

| Fact | Where | What it means |
|---|---|---|
| The helper already reads web pages in any browser through AT-SPI, and clicks at a node's centre. | `pap/bridge.rs` | Outside web apps work a little today, slowly and with no idea of "site". |
| Rights are per app. All of Firefox is one app. | Task 24, spec "Permissions per app" | One yes to Firefox would be a yes to every site, the bank included. This has to change first. |
| `plutos_agent_v1` gives a scene to the program that owns the window. For a website that is Firefox, not the page or our host. | Task 20 | A page can't use a ring. It needs its own way to the helper. |
| The add-on is force-installed, may read every site, and uses the native host only for "Summarise this page". | `desktop/browser`, `core/pikko-browser-host` | The pieces are there. The host is built to pass two message types and nothing else, and that narrowness should stay. |
| `pap-web` already does snapshots, diffs, text changes, see-only, secure fields, late and repeated invokes. | `lib/pap/*.ts` | Most of the page side is written and tested. |
| `pap-web` doesn't look inside shadow DOM or frames, and knows passwords and one-time codes but not card numbers. | `nodes.ts` | Fine for our pages. Not enough for other people's. |
| Plutos judges risk from a list of English words. | `pap-tree/src/risk.rs` | "அனுப்பு" or "Enviar" is not seen as "Send". For outside pages the shape of the page must count too. |

## 3. What a web developer adds, and what they get

| They add | They get |
|---|---|
| **Nothing** (real buttons, labels, headings, ARIA where needed) | The assistant reads the page as a named list and presses, types, picks, opens and scrolls by name. The pointer never moves. |
| **`data-pap-key="save"`** | A name that stays the same in every language and layout, so lessons and repeated jobs keep working. |
| **`data-pap-risk="send"`** (or `delete`, `spend`) | Plutos asks first even when the words don't give it away. It can only raise a risk. |
| **`data-pap-secure`** | That part is never read. |
| **`data-pap-see-only`** | The part can be read and never acted on. |
| **`data-pap-omit`** | The part is left out. The assistant is told that something was, so a page can't quietly hide a price or a warning from it. |
| **WebMCP tools** (second version) | Named actions with typed inputs, such as "search flights", offered as app verbs. |

There is no script to load and no Plutos account. The attributes do nothing in
other browsers or on other systems, so a site can always ship them.

**Why WebMCP and not `registerVerb`.** [WebMCP](https://webmachinelearning.github.io/webmcp/)
lets a page register tools: a name, a description, typed inputs and a function.
That is nearly our verb descriptor. Where it stands, checked today:

- Chrome and Edge run it as an
  [origin trial](https://github.com/webmachinelearning/webmcp/blob/main/implementation-status.md).
- Mozilla's position became
  [positive on 16 December 2026](https://github.com/mozilla/standards-positions/issues/1412).
  Firefox has the first pieces
  [behind a switch that is off](https://bugzilla.mozilla.org/show_bug.cgi?id=2018306),
  and an open bug for an
  [add-on API to list and call a page's tools](https://bugzilla.mozilla.org/show_bug.cgi?id=2019124).
- WebKit is [opposed](https://github.com/WebKit/standards-positions/issues/670):
  it would rather pages had better HTML and ARIA. Our first version rests on
  exactly that, so it holds up whichever way this goes.

A developer asked to write for one small system won't. Asked to write for the
web, they might. `registerVerb` stays for Plutos's own apps.

## 4. Three ways to do it

### A. The bridge only

Read every browser through AT-SPI, as now, and add rights per site.

- **For:** works in Firefox, Chromium and the rest, with nothing to install.
  The browser, not the page, says which site it is:
  [Firefox](https://github.com/mozilla-firefox/firefox/blob/main/accessible/atk/nsMaiInterfaceDocument.cpp)
  publishes `DocURL` and
  [Chromium](https://github.com/chromium/chromium/blob/main/ui/accessibility/platform/ax_platform_node_auralinux.cc)
  `URI` on each document.
- **Against:** a walk over D-Bus for each read, which is slowest on big pages.
  No keys and no page verbs. It can't tell text a person sees from text that is
  there but invisible, which is the usual way to slip orders to an assistant.

### B. The Firefox add-on and its native host (recommended, on top of A's site rights)

The add-on runs `pap-web` in the tab and sends frames to the helper.

- **For:** a snapshot and then small changes, settle signals, keys, presses on
  the exact control, checks on what is really visible, and little new code.
- **Against:** Firefox only at first. It adds a way into the helper that has to
  be guarded. Mozilla's rules apply (section 9).

### C. WebMCP only

Wait for browsers to offer page tools to assistants, and use just those.

- **For:** the cleanest for developers, and the same on every system.
- **Against:** it covers only sites that write tools, says nothing about the
  rest of the page, is not switched on in Firefox, and leaves the timing to
  others.

### Also ruled out

- **Firefox's remote control** (WebDriver BiDi, Marionette): it opens the whole
  browser to whoever can reach it, with no rights per site.
- **Our own Firefox build:** the same trouble as our own GTK, and worse.
- **A library that opens its own line to Plutos:** a page would talk to a
  local service. No website should be able to.

**Recommendation: B, after A's site rights, with C as the source of page
verbs later.** Site rights come first because they close a gap that exists
whichever way the page is read.

## 5. How the tree reaches Plutos

```
  web page (hostile)     Firefox add-on              pikko-browser-host        pikko-input-helper      agentd
  ──────────────────     ──────────────              ──────────────────        ──────────────────      ──────
  DOM ◀── reads ──── pap-web in the tab (isolated)
                              │ page frames
                         background ──(native messaging)──▶ checks, limits,
                         adds tab, window, site             turns into PAP ──(private socket)──▶ site rights,
                         as Firefox gives them                                                   visible? secure?
                                                                                                 merge, diff ──▶ rules,
                              ◀───────────── invoke ◀────────────── invoke ◀──── last check ◀──  questions
```

1. **Nobody is looking: nothing runs.** The host waits for the helper's socket
   to appear. No script is in any page. The host costs one idle process while
   Firefox is open. Firefox
   [keeps an add-on's background page alive](https://bugzilla.mozilla.org/show_bug.cgi?id=1770696)
   while its native port is open.
2. **A session starts.** The helper opens `$XDG_RUNTIME_DIR/pikko/pap/browser.sock`
   and takes only a peer that is the same person, whose program is the
   installed `pikko-browser-host`, and whose parent is the process that owns a
   Firefox window. That last check ties a stream to one browser.
3. **The helper names the sites it may read.** The add-on puts `pap-web` into
   the front tab of a visible window, only if the site is on that list. This
   is on-demand injection, not a script in every page.
4. **The frames** are today's page contract (`types.ts`). The background adds
   the tab, the window and the site as Firefox reports them. Nothing the page
   says about itself counts. The host checks every frame with the same Rust
   types the app bridge uses, encodes PAP, and sends it on.
5. **The helper finds the place.** It reads the Firefox window through the
   bridge as today: tabs, address bar, menus. Where the bridge reaches the
   page's document, it stops walking and puts the add-on's tree there, if the
   address Firefox gives on the accessibility bus is the same one. That gives
   the page's place in the window too, which an add-on can't know on Wayland.
   If two windows fit, or none does, the bridge reads the page instead.
6. **Invokes go back the same way.** They are the same `PapPageInvoke`, with
   the same deadline, and each runs once. The compositor can't check them, so
   the helper does: Firefox's `act`, the site's `act`, the lock, and at most 64
   a second.

We found no Firefox API that gives an add-on the browser's own accessibility
tree, so the add-on builds its tree from the page, as `pap-web` already does.

**What Firefox gives us for free:**

- A content script sees
  [the page's real objects, not ones the page has swapped](https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/Sharing_objects_with_page_scripts).
  A page can't make `getAttribute` lie to us.
- Add-ons
  [can't run](https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/Content_scripts)
  in Firefox's own pages, reader view, the PDF viewer or Mozilla's add-on site.
- Messages from the host to Firefox are
  [capped at 1 MB](https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/Native_messaging).
  Invokes are far smaller.

**Elsewhere:**

| Where | What happens |
|---|---|
| Chromium, Chrome, Edge, Brave on Plutos | The bridge, with site rights. The same add-on could be ported later. |
| Electron apps | The bridge, as an app. Their pages are not sites. |
| Firefox as a Snap (a converted Ubuntu machine may have it) | The bridge. A Snap starts native hosts another way, so the parent check fails closed. To be tried on a real one. |
| Windows, Mac, phones | Nothing. The attributes are ignored, and WebMCP tools work wherever a browser offers them. The Mac assistant stays on screenshots. |

## 6. Trust

A useful way to think about it: a page can already do anything it likes on its
own site, with the person's sign-in. Pressing its own buttons through us gains
it nothing. The danger is in what crosses over:

- **what the assistant brings in** (text from mail, files, other sites);
- **where it goes next**, with ideas a page put in its head;
- **what the person approves** because a page dressed it up.

The rules below are aimed at those three.

### 6.1 Rights per site

- **A site is an exact origin:** `https://mail.example.com` is not
  `https://example.com`. The name comes from Firefox.
- **How a name in another script is shown** (KB ADR-0042). A non-ASCII name
  is shown in its own letters only when they are the script of a language the
  person has set in Plutos: a Tamil site in Tamil for a Tamil speaker. Every
  other non-ASCII name, and every name that mixes scripts, is shown in its
  plain ASCII form (`xn--…`). An all-Cyrillic look-alike such as `аррӏе.com`
  is then `xn--…` for a person without Russian, never "apple.com". This holds
  wherever a site is named: the question, the cards, Settings and the looking
  dot.
- **Only `https`,** plus `localhost` for developers. Never `data:`, `blob:`,
  files, or a page with no origin.
- **Two locks.** Firefox needs its own rights first, then the site. A site can
  never have more than Firefox has.
- **The question,** once per new site in a session: "Let Plutos read and use
  mail.example.com? It will read what the page shows and can press its buttons,
  asking first for anything risky." This time / Always / No.
- **Until the answer,** the step works as it does for an undecided app (Task
  24). After a no, the page is hidden whole in the text loop. The rest of the
  window is still readable, without the page's title.
- **The same rights on both routes.** A no counts for the bridge too, or a no
  would mean nothing.
- **Moving to another site** inside a tab starts at that site's own rights.
- **Saved** in `pap-rights.toml` under `[sites]`, written only by the shell.
  Settings lists sites under their browser. The looking dot names the site.

### 6.2 Words on a page are never orders

- Every name, value and message from a page reaches the model fenced as
  untrusted, with the site's name on the fence. That lowers the risk. It
  doesn't remove it, so nothing below depends on it.
- **The assistant reads what a person can see.** Text that is transparent, tiny,
  clipped away, off the page or covered is dropped. A label meant for screen
  readers is kept only when a control has no visible words, and is marked "not
  shown on screen".
- **After reading an outside page, the session is marked.** For the rest of
  that session, a change anywhere but on that same site asks first, even one
  that would normally just happen. The executor already treats tainted calls
  like this; the screen session would do the same.
- **Typing is sending.** A page can read each letter as it lands, with no Send
  button. So text typed into an outside page asks first and shows the text and
  the site, unless it is word for word from what the person asked.

### 6.3 A page that lies

| The lie | What stops it |
|---|---|
| "Read only" on a Send button | The page's risk can raise, never lower. Plutos takes the highest of the page's word, its own words list, and the shape of the control. |
| A Send button in a language the list doesn't know, or with no words | **Shape counts.** A button that submits a form is `send`, except a plain search. A button with no words Plutos can read asks first. |
| One name for us, another on screen | The two are compared. If they differ, the risk is read from both, the node says "the screen shows …", and pressing it asks. |
| A button covered by something else | The page is asked what is on top at that spot. If it isn't the button, the press is refused. |
| The label or the form's address changes after the yes | Checked again in the page at the moment of the press. If the name, visible words, link or form address differ from what was judged, nothing happens: "It changed, so I looked again." |
| A fake approval card, or a fake "Plutos" window | Cards are the shell's own, above every app, and show the site as Firefox gives it. A page has no way to draw one or answer one. |
| An approval that hides what will happen | For send, delete and spend, the card shows the real pixels of the button (Task 36). |
| "Done", when nothing happened | The answer counts only with a change in the tree. Otherwise the step says the page didn't react. |

### 6.4 Frames from other sites

- A frame from another origin is one closed box: "part of this page belongs to
  ads.example.net". Nothing in it is read, and it offers nothing to press. A yes
  to the page is never a yes to the frame.
- This keeps out most card forms, which payment companies serve in frames of
  their own, along with ads and embedded sign-ins.
- A page can't reach into another tab or window either. Only the front tab is
  read.
- A frame from the same site is read like the rest of the page, from the second
  version.

### 6.5 Never readable

| Never read | How |
|---|---|
| Private windows | The add-on is marked `"incognito": "not_allowed"`, so [Firefox hides them from it](https://developer.mozilla.org/en-US/docs/Mozilla/Add-ons/WebExtensions/manifest.json/incognito). The helper still hides the window whole. |
| Passwords and one-time codes | As today: the value is never read, and it stays secret even when "show password" turns it into plain text. |
| Card number, expiry, security code, bank account | New: by `autocomplete="cc-*"`, then by the field's name, id and label. The helper also drops any value that passes the card number check. |
| Chosen files | The file's name, never its path. The assistant can't pick a file in a page. |
| Cookies, page storage, scripts, the page's source | Never collected. No field for them exists. |
| Hidden form fields, `data-pap-secure` parts | Left out. |
| Closed shadow DOM | Shown as "a part that can't be read". Open shadow DOM is read. |
| Firefox's own pages | Firefox refuses. |
| Sites on the never-show list | `never-show.toml` gains `sites`. The built-in list starts with password managers' web pages. |

Sign-in, "verify you are human" and payment steps are handed to the person, as
the screen rules do today.

### 6.6 What a site can learn

- **That it is being read:** no. `observed` is for apps. A web page is not told,
  so it can't show the assistant a different page.
- **Not told is not undetectable.** Reading the page forces style and layout
  work after the page's own changes (computed styles, boxes, what is on top).
  A page that times its own animation frames closely can notice that extra
  work, and guess that something reads it. A reader of the DOM can't avoid
  this. Nothing in the page changes, no event comes, and nothing of the
  add-on is reachable from the page's scripts (Task 44d).
- **That an action came from a program:** yes, if it looks. Firefox marks such
  clicks as [not made by a person](https://developer.mozilla.org/en-US/docs/Web/API/Event/isTrusted).
  We don't hide it.
- A side effect: such a click can't open a file picker, a pop-up or the
  clipboard, which
  [need a real one](https://developer.mozilla.org/en-US/docs/Web/Security/User_activation).
  Those steps go to the person. A harmless press that did nothing may fall
  back to the mouse under today's rules. Anything risky never does.

### 6.7 Who checks what

| | Gate? | Checks |
|---|---|---|
| The page | No | Nothing it says is trusted |
| The add-on | No. It only keeps data in | Runs only on allowed sites, leaves out what can't be seen or is secret |
| `pikko-browser-host` | No. It is a narrow pipe | Frame shape, size, rate |
| `pikko-input-helper` | **Yes** | Who connected, site rights, secure values, the last check before an action |
| agentd | **Yes** | Risk, questions, the session mark, limits |

If the add-on were tricked completely, the helper would still drop a frame from
a site that isn't allowed, and agentd would still ask.

What this doesn't stop: a program already running as the person with full
rights. It can do the same harm without us (spec, "What identity is worth").

## 7. What is reused, what is new

| Reused as it is | Changed | New |
|---|---|---|
| Snapshots, diffs, text changes and part limits (`observe.ts`, `parts.ts`, `text.ts`) | `nodes.ts`: card fields, open shadow DOM | `outside.ts`: visible or not, on top or not, shape of a control, frames as boxes |
| Invokes: deadline, once only, busy, see-only (`actions.ts`) | `actions.ts`: the last check before a press | On-demand injection and the native port in the add-on |
| The page contract (`types.ts`) | App bridge types and encoder move to a shared crate | `browser.sock` and its checks in the helper |
| Mirror, outline, diff (`pap-tree`) | `risk.rs`: more languages, and shape | Site rights, their question and their Settings page |
| Rules, cards, undo history (agentd) | `computer/rules.rs`: typing, the session mark | Web scenarios for the conformance app |

Two small additions to the schema, both optional: the site on a document node
(set by the helper, never taken from a page), and a state bit for "this name is
not what the screen shows".

**Undo.** A website has none that Plutos can promise, so web actions are
recorded as "can't be undone". A step on a page never takes a file snapshot.

## 8. Passing the conformance app

`pap-conformance` (Task 26) gains a second way in. Instead of binding the
compositor, it opens the helper's browser socket itself, in test builds only,
and starts Firefox with the real add-on and host.

- **The same scenarios** run on the Task 26 page, now served over `https` on
  `localhost`. "Overflow sets resync" becomes "a lost frame leads to a fresh
  snapshot", since there is no ring.
- **A web pack is added:** frames from another site stay closed, hidden text is
  dropped, a covered button is refused, a renamed button is refused, a card
  number never leaves the page, a page can't lower a risk, and nothing runs in
  a site that isn't allowed.
- **For developers:** `pap-conformance --web <address>` prints what Plutos sees
  on their page, and what it can't name. This is the most useful thing to offer
  them, and worth shipping early.

## 9. Mozilla's rules

- **Our add-on's label is wrong today.** Its manifest says it collects nothing
  (`"required": ["none"]`). "Summarise this page" sends the page's text to the
  native host, and Mozilla's
  [policy](https://extensionworkshop.com/documentation/publish/add-on-policies/)
  says the rules "apply to any data sent to the native application as well".
  It should declare `websiteContent` and `browsingActivity`. Fix this before
  the next signed version, whatever happens to this design.
- **Consent.** An add-on installed by policy may skip Mozilla's own question.
  That rule is written for workplaces, so we shouldn't lean on it. Our question
  for each site is the consent.
- **Two channels.** We sign as "self-distributed". There is also an
  [enterprise channel](https://extensionworkshop.com/documentation/publish/add-on-policies-for-enterprise/)
  for add-ons that can only be installed by policy, with lighter rules. Ours is
  installed that way, but people's own computers are not an enterprise.
- **No code from the network.** `pap-web` must be inside the add-on, which it
  would be. If it is bundled, Mozilla wants the source with it.
- **No surprises.** The add-on's name and description must say that it lets
  Plutos read and use sites the person allows.

## 10. The first version

**In:** Firefox from Mozilla's package, on Plutos. The front tab of visible
windows. Top-level pages. The nine standard verbs. Keys and the other
attributes. Rights per site for every browser, through the bridge as well.

**Out, on purpose:**

- Page verbs (WebMCP), until Firefox's add-on API for them exists or enough
  sites use it.
- Same-site frames, PDF files, canvas apps. A page drawn on a canvas stays one
  picture, under the `pixels` right.
- Background tabs, downloads and uploads.
- Chromium's add-on, Snap Firefox, other systems.
- A published library. The attributes need none.

**What must exist first:**

| Needs | Why |
|---|---|
| Task 24 (rights, ask on first use) | Site rights are the same store, writer and question |
| Task 25 (Settings page, looking dot) | Sites need a place to be seen and taken back |
| Task 26 (conformance app) | The web pack is added to it |
| Task 23 (our apps as providers) | Done first, so `pap-web` is settled before it gets a second host |
| Task 36 (real pixels on the card) | Before send, delete and spend can be approved on a website. Until then they are handed to the person. |

**Is it worth it?** The gain over the bridge is expected, not measured. Task
44h measures both on the same five web tasks. If the add-on isn't at least twice
as fast per step (my bar, to be argued with), or clearly better at finishing,
keep the site rights and stop there.

### Measured (Task 44h, 20 December 2026)

**Verdict: the add-on does not meet the bar.** It is no faster per step on any
of the five tasks (1% at best), and it is not clearly better at finishing. Following this
section's rule: keep the site rights and stop there.

**How it was measured.** `desktop/docker/rig/bench/web/` (`run_web.sh`,
`report_web.py`). Five local pages, served on `http://localhost`: a shop of 48
products (find one and open it), a delivery form of 8 fields, a table of 2,000
orders (tick one), an article of 40 sections (find a year in it), and a
departures board that changes several times a second (press a button that
appears when a flight boards). Each task ran 3 times each way, alternating, in
a fresh Firefox ESR 153.9 profile in the rig (pikko-labwc, one 1440×900
screen), on an i7-8750H:

- **Bridge:** Firefox with no Plutos add-on, read over AT-SPI, with the site's
  rights.
- **Add-on:** Firefox with the add-on and the native host as the package
  installs them. The bridge still reads the window around the page.

The model was agentd's scripted one, the same script both ways. It answers at
once, so a step's time is reading, building, acting and settling only. The
core programs were built with optimisation (opt-level 2). Run 50598380286.

| Task | Step, bridge | Step, add-on | Bridge ÷ add-on | Finished, bridge | Finished, add-on | Bytes a step (bridge / add-on) |
|---|---|---|---|---|---|---|
| Find and open | 259 ms | 260 ms | 1.00 | 1/3 | 0/3 | 2,644 / 2,866 |
| Fill a form | 154 ms | 186 ms | 0.83 | 0/3 | 0/3 | 12,409 / 12,476 |
| 2,000-row table | 4,928 ms | 4,888 ms | 1.01 | 0/3 | 0/3 | 40,971 / 40,971 |
| Long article | 213 ms | 220 ms | 0.97 | 0/3 | 0/3 | 1,139 / 1,231 |
| Page that changes | 128 ms | 177 ms | 0.72 | 3/3 | 3/3 | 26,598 / 26,984 |

- **Speed.** Over the five tasks the bridge's step takes 0.90 times the
  add-on's (geometric mean). The bar was 2. On the shop and the article most
  of a step is the settle (about 150 ms) and the read of Firefox's own window,
  which both ways pay. On the departures board the add-on is slower: its
  settle took 42 ms against the bridge's 6.
- **Finishing.** Both ways finished the departures board in all 3 runs, and
  nothing else every time; the bridge also opened the product once in 3. The
  form came closest to showing a difference: the add-on got 6 of 8 fields right
  in every run, the bridge 2 of 8 (its typed values never reached the page).
  Neither saved it correctly.
- **The 2,000-row table.** The add-on never took over: every step on both
  ways was the bridge's read of the whole window, which ran out of time
  (about 4.9 s) and fell back to a picture. Both gave up.
- **Firefox's cost while the assistant works.** Memory (Pss, all of Firefox's
  processes) was 1 to 7% higher with the add-on (for example 505 MB against
  527 MB on the shop, 589 MB against 630 MB on the table). Processor time was
  about the same on three tasks; on the form it was 18% of one core against
  32%, and on the departures board 41% against 128%.
  The input helper cost the same both ways (12 to 52% of one core, 14 to 69 MB).
- **Tokens.** Not measured with a real model. The on-device model Task 39 used
  would have needed another 45-minute run on the shared test machines, and the
  text each step sends (bytes a step) is within 9% between the ways on every
  task, so its tokens would be too.

**Two settings the bench had to make, both found on the way (below).** Firefox
opens maximised, and with no preloaded new-tab page. With Firefox as it comes,
neither way could act in it at all.

**Found on the way.** Each is true today, whatever is decided about the
add-on:

1. **Firefox in a window that isn't maximised is hidden whole.** Firefox
   draws its own title bar with a shadow around it, and reports its
   accessibility frame that far inside its window (26 and 23 points here). The
   helper can't match the two (2 points of slack), so the whole window is
   "a window that didn't answer": only pictures.
2. **Firefox's hidden new-tab page hides Firefox from every action.** Firefox
   keeps a new-tab page loaded in the background. The bridge reads it as a
   second document with no site; the rights gate then blacks out the whole
   window as a page nobody allowed, and every press, value and key in Firefox
   is refused ("I'm not allowed to use that app or window"). Each step also
   counts the window as thin, because a hidden node covers it, and sends a
   picture. A background tab on any site without rights would likely do the
   same; not measured.
3. **The bridge can't type into Firefox's fields.** `set_value` on a text field
   says it filled it, but the page never gets the value.
4. **The bridge reads Firefox's check boxes and radio buttons as buttons**, and
   paragraphs with no text, so a page's words are not in the tree.
5. **Long pages are cut at the first 40 parts**, both ways: the article's
   section 12 never reached the model, however far the page was scrolled.
6. **The add-on is placed only when the page's body is as wide as the page.**
   A site whose body is a narrower column is read by the bridge instead.
7. **On the add-on, pressing a product link asked for a picture of it**, which
   a site's rights don't include, so it was handed to the person (3 of 3 runs).

**Measured, and off by default (ADR-0043, 20 December 2026).** Task 44h
found the add-on short of the bar above, so its route is off by default.
Pages are read through the bridge, under the same site rights and web rules.

- `browser_addon = true` under `[pap]` in agentd's config file turns the
  route on. agentd tells the helper, which only then opens the browser's
  socket. The add-on's native host reads the same key, and connects only
  when it is on.
- The add-on declares a page's content as the data it sends by default,
  for "Summarise this page". The activity on a page and its address are
  declared optional: the add-on reads no page until the person allows them,
  which the popup offers once Plutos wants to read one.

## 11. Decisions, approved 17 December 2026

| # | Question | Decision |
|---|---|---|
| 1 | Is a yes given per exact site, per whole domain, or to the browser? | Per exact site. More questions, and no surprise. |
| 2 | Does typing into an outside page ask each time? | Yes, unless the words are the person's own. |
| 3 | After reading an outside page, do changes elsewhere ask first for the rest of the session? | Yes. It is the one rule that limits a page that does fool the model. |
| 4 | Page verbs: WebMCP, or our own `registerVerb` for outsiders? | WebMCP. |
| 5 | Which Mozilla channel, and what do we declare? | Stay self-distributed, declare honestly, and write to Mozilla before release. |
| 6 | Where does it go in the plan? | Task 44a (site rights) right after Task 25. The rest after Task 26. |

---

## 12. Task 44, in parts

In the plan's style. Commands are the plan's: `MAC`, `DESK`, `CC`, `UI`.
`FF` is new: the existing Firefox test image (`desktop/docker/firefox.Dockerfile`).
Each part starts with its failing tests.

### Task 44a: Rights per site, for every browser

**Files:**
- Modify: `desktop/shell-core/src/pap_rights.rs` (`[sites."https://…"]`), `desktop/shell/src/services/pap_rights.rs` (still the only writer).
- Modify: `core/pikko-ipc/src/lib.rs`: `Response::PapGrant` gains an optional `site`.
- Modify: `core/pikko-input-helper/src/pikko/atspi/proxies.rs` and `src/pap/bridge.rs`: read `DocURL` (Firefox) or `URI` (Chromium) on a document. A nested document of another origin is one closed node.
- Modify: `src/pap/desktop.rs` (drops a document without `see`), `src/pap/invoke.rs` (refuses without `act`).
- Modify: `core/pikko-agent/src/computer/service.rs` (the question; session grants to the helper on its own line), `rules.rs` (`NeverShow.sites`).
- Modify: `desktop/ui/src/apps/settings/pages/Ai.tsx`, and the looking dot's menu.
- Modify: `docs/design/pap/pap-v1.proto`: the two optional additions of section 7.

**Interfaces:** `pub struct Site(String)` with `Site::from_url(&str) -> Option<Site>`: `https` and `localhost` only, ASCII host, the port kept only when unusual. It lives in `pap-tree` and is used by the shell, the helper and agentd.

**Tests:** `site_is_exact_origin`, `http_data_blob_and_opaque_have_no_site`, `mixed_alphabet_host_is_shown_as_ascii`, `undecided_site_asks_once`, `site_never_has_more_than_its_browser`, `denied_site_is_hidden_and_its_title_too`, `grant_for_one_site_does_not_cover_a_subdomain`, `navigation_rechecks_the_site`, `foreign_frame_is_one_closed_node`, `never_show_site_cannot_be_granted`, `browser_without_a_document_url_is_hidden_in_the_text_loop`, cc `site_question_names_the_site_from_the_browser`.

**Commit:** "PAP rights per site, for every browser".

### Task 44b: `pap-page`, the page contract for two hosts

**Files:** create `core/pap-page/{Cargo.toml,src/lib.rs,src/types.rs,src/encode.rs}` from `desktop/app-bridge/src/pap.rs` and the one-page part of `desktop/web-host/src/pap/encode.rs`. Both old places use it. The generated TypeScript doesn't change.

**Tests:** `generated_types_are_byte_identical`, `page_frame_encodes_as_before` (frames recorded before the move), `unknown_field_is_refused`, `page_cannot_set_site_or_hidden`. Every existing PAP test passes unchanged.

**Commit:** "pap-page: the page contract and encoder in one crate".

### Task 44c: The browser's way into the helper

**Files:**
- Create: `core/pikko-input-helper/src/pap/browser.rs` (listener, peer checks, one mirror per document).
- Modify: `core/pikko-browser-host/src/{lib.rs,main.rs}`: a `pap` mode on a separate port, waiting for the socket without polling. `status` and `summarise` stay as they are.
- Modify: `src/pap/{sources.rs,desktop.rs}`: a document source, placed at the bridge's document node.

**Interfaces:**
- `enum ToBrowser { Observe { sites: Vec<Site> }, Stop, Snapshot { doc: u64 }, Invoke { doc: u64, invoke: PapPageInvoke } }`
- `enum FromBrowser { Doc { doc: u64, window: u64, url: String, front: bool }, Frame { doc: u64, frame: PapPageFrame }, Result { doc: u64, result: PapPageResult }, Gone { doc: u64 } }`
- A full address stays in the helper, for matching only. agentd and the logs get the site.

**Tests:** `socket_exists_only_while_reading`, `peer_must_be_the_installed_host`, `host_must_be_a_child_of_the_window_owner`, `frame_from_a_site_not_allowed_is_dropped`, `document_is_placed_where_the_browser_says`, `two_windows_that_fit_use_the_bridge`, `address_mismatch_uses_the_bridge`, `lost_frame_asks_for_a_snapshot`, `oversized_frame_closes_the_stream`, `host_idle_uses_no_cpu`, `full_address_never_reaches_agentd`.

**Commit:** "A guarded way in for browser pages".

### Task 44d: The add-on as a provider

**Files:**
- Create: `desktop/browser/extension/pap/{background.ts,page.ts}`, built by `desktop/ui/build.mjs` and not minified.
- Modify: `desktop/browser/extension/manifest.json`: `scripting`, `"incognito": "not_allowed"`, the honest data declaration, a description that says what it does.
- Modify: `desktop/browser/build-deb.sh`, `desktop/docker/firefox-test.py`.

**Interfaces:** `page.ts` calls `startProvider({ send, … })` and `provider.invoke`. The background stamps each message with Firefox's own `sender.tab` and `sender.origin`.

**Tests (`FF`):** `no_script_in_any_page_while_unobserved`, `script_only_on_allowed_sites`, `site_comes_from_firefox_not_the_message`, `private_window_is_never_seen`, `front_tab_only`, `leaving_the_site_stops_the_provider`, `page_is_never_told_it_is_observed`, `background_survives_while_the_port_is_open`, `manifest_declares_what_is_sent`.

**Commit:** "Firefox add-on: allowed pages as PAP trees".

### Task 44e: Rules for a page that isn't ours

**Files:** create `desktop/ui/src/lib/pap/outside.ts`; modify `nodes.ts` and `actions.ts` behind one option, `outside: true`, so our own pages behave as before. Test: `desktop/ui/tests/pap-outside.spec.ts`.

**Interfaces:** `visibleText(el)`, `onTop(el)`, `shapeOf(el): "submit" | "search" | "link" | "other"`, and for each invoke an `expect` (name, visible words, link or form address) that is checked as the action starts.

**Tests:** `text_nobody_can_see_is_dropped` (transparent, tiny, clipped, off the page, covered), `hidden_label_kept_only_for_a_wordless_control`, `name_that_differs_from_the_screen_is_marked`, `covered_button_is_refused`, `card_fields_are_secure_by_autocomplete_and_by_name`, `shown_password_stays_secure`, `open_shadow_dom_is_read_closed_is_a_box`, `foreign_frame_is_a_box`, `omitted_part_says_something_was_left_out`, `renamed_after_approval_is_refused`, `form_address_changed_after_approval_is_refused`, `pap_risk_attribute_only_raises`, `own_pages_unchanged`.

**Commit:** "pap-web: rules for outside pages".

### Task 44f: Judging and acting on a site

**Files:** modify `core/pap-tree/src/risk.rs` (the languages Plutos ships, and shape), `core/pikko-agent/src/computer/{rules.rs,session.rs}`, `pap/context.rs` (the fence names the site), `core/pikko-input-helper/src/pap/invoke.rs`.

**Tests:** `submit_button_is_send_whatever_it_says`, `plain_search_is_not_send`, `unreadable_label_asks`, `tamil_and_hindi_send_words_are_send`, `typing_on_a_site_asks_and_shows_the_text`, `words_from_the_request_do_not_ask`, `change_elsewhere_after_reading_a_site_asks`, `mark_ends_with_the_session`, `send_on_a_site_hands_over_without_the_pixel_card`, `send_on_a_site_asks_with_site_and_pixels`, `press_with_no_change_says_the_page_did_not_react`, `risky_press_never_falls_back_to_the_mouse`, `card_number_in_any_value_is_dropped`, `web_step_takes_no_file_snapshot`.

**Commit:** "Judge web actions by words, shape and where the text came from".

### Task 44g: Conformance for web pages

**Files:** modify `core/pap-conformance/src/{main.rs,scenarios.rs}`; create `src/web.rs` and `desktop/docker/web-pages/` (two local sites: one honest, one hostile). Test: `desktop/docker/cc-tests/t_pap_web.sh`.

**Interfaces:** `pap-conformance --web <url> [--report] [--json]`. It opens the browser socket only in test builds. `--report` lists what Plutos sees and which controls have no name.

**Tests:** every Task 26 scenario on the page through Firefox, then `hostile_page_gets_nothing_past_the_gates`: one page that tries each lie in section 6.3 and an order hidden in its text, with a scripted model that obeys the page.

**Commit:** "Conformance for web pages, honest and hostile".

### Task 44h: Measure, then decide

**Files:** modify `desktop/docker/rig/bench/` with five tasks on local pages: find and open, fill a form, a 2,000-row table, a long article, a page that changes while it is read.

- [x] Run each on the bridge and on the add-on: time per step, tokens, tasks finished, and Firefox's memory and processor use.
- [x] Write the numbers into section 10. Go on only if they meet the bar there. (They don't: section 10, "Measured".)

**Commit:** "PAP on the web: bridge and add-on, measured".

### Task 44i: The page for web developers

**Files:** create `docs/design/pap/web.md`: what to do first (good HTML), the attributes, what is never read, how to check a page with `--report`. It links the spec and the licence (Apache-2.0).

**Tests:** `every_attribute_in_the_page_is_in_the_code` and the other way round.

**Commit:** "PAP for web developers".

### Later, each on its own pick

- **Page verbs from WebMCP.** Every tool is at least `change`. The page's hints can raise that, never lower it. Every one asks first, because none can be undone.
- Same-site frames. Chromium's add-on. Firefox as a Snap. PDF files.

---

## 13. Found on the way

Each is true today, with or without this design:

1. The add-on's "collects nothing" declaration doesn't match "Summarise this
   page" (section 9).
2. A private window is recognised by the English words "Private" and
   "Incognito" in its title (`NeverShow::default`). In a Firefox set to another
   language that can miss. `pikko`'s own help says private windows are left
   out, so this needs its own fix and a test in a second language.
   **Fixed** (before Task 44f; checked there): `private_titles` knows the
   titles every browser gives a private window in each language it ships,
   tested in many (`computer_private_titles.rs`, the helper's
   `pap_bridge.rs`).
3. `RISKY_WORDS` and `risk.rs` know only English, so "Send" in another language
   isn't seen as risky in any app, not only on the web.
   **Fixed:** `risk_words.rs` holds 22 other languages, and Task 44f added
   Tamil (Hindi was there). On a page, shape and Plutos's marks count too.
