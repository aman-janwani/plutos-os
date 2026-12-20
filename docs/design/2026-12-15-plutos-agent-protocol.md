# Plutos Agent Protocol spec

15 December 2026

The Plutos Agent Protocol (PAP) lets the agent read every app as a live,
named tree of what it shows and act on it by name, so screenshots become the
exception instead of every step.

Apps push a full tree once, then only the changes. The agent keeps a local
copy, sends the model a short text diff, and calls actions like "press Save"
instead of clicking at coordinates. Pixels are used only for parts that draw
their own picture, such as a game or a canvas.

The five design choices:

1. **Push, not pull:** apps send changes as they happen, tied to the frame
   they belong to. No per-property round trips, unlike AT-SPI.
2. **Two planes:** a Wayland extension on pikko-labwc's trusted socket says
   who may talk to whom; a shared-memory ring carries the tree data.
3. **Stable keys and named actions:** each control gets a key that doesn't
   change with language or layout, and apps register what they can do with a
   risk class.
4. **The helper stays the gate:** pikko-input-helper remains the only process
   that sees app content. It redacts, merges and diffs before anything
   reaches agentd.
5. **Undo and rules stay where they are:** every action goes through agentd's
   tiers and change ids, with app undo tokens first and btrfs snapshots
   behind them.

The main payoff is not IPC speed. It is that the model reads about a hundred
tokens of text per step (an estimate, see Goals) instead of an image, which
also lets the on-device model drive apps when "This device only" is on.

## Goals

PAP should beat a live video stream on speed per step, data moved, offline
use and how exactly an action lands. It does this by sending meaning, not
pixels.

| | Screenshots (Plutos 0.4.0) | Live video (Skydive) | PAP tree diffs |
|---|---|---|---|
| What the model reads each step | A full PNG plus an element list | Video frames of the screen | A text diff of what changed |
| Data per step | Hundreds of KB to a few MB per 1080p PNG (estimate) | A continuous stream; rate not published | Hundreds of bytes for a typical change (estimate) |
| Model input per step | Roughly 1,000 to 2,000 image tokens, varies by model (estimate) | Not published | Roughly 50 to 200 text tokens (estimate) |
| How an action lands | Element id or a guessed point | A guessed point | A named action on a node |
| Knowing the screen has settled | Wait and look again | Watch frames | The app reports busy and idle |
| Works offline | No: a cloud vision model is required | No | Yes: a small local text model can read diffs |
| Cost on an 8 GB student laptop | Capture, PNG encode, upload each step | Continuous capture and upload | Idle unless something changes |

Targets for the first build, to be measured against the screenshot path on
the practice app:

- **Steps per minute:** at least 5 times the screenshot loop.
- **Model tokens per step:** at least 10 times fewer.
- **Action success:** no step ever lands on a guessed point when the target
  has a node.
- **Offline:** a full task in a built-in app with "This device only" on.

Non-goals: replacing Orca or AT-SPI for screen readers, and controlling apps
that publish nothing beyond what the pixel fallback can do.

## How Plutos reads and controls the screen today

In 0.4.0 (main at commit 6b61572, 15 Dec 2026), `pikko look` and `pikko do`
send a redacted PNG screenshot and a flat element list to a cloud vision
model, one step at a time. Most of what PAP needs already exists; what's
missing is a push model and a text-first loop.

| Part | What it does today | What PAP reuses |
|---|---|---|
| pikko-input-helper | The only process that sees the screen and sends input. agentd's child over fd 3. | Stays the gate. Becomes the PAP broker and diff engine. |
| AT-SPI reader (`walk.rs`) | Pulls each app's tree over D-Bus with hand-written zbus proxies. Hides whole any window it can't fully read. | Becomes the bridge for apps without a native provider. Same fail-closed rule. |
| pikko-labwc | labwc 0.9.3 with Plutos patches: `pikko_toplevel_info_v1`, `pikko_input_activity_v1`, `pikko_shell_control_v1` on a trusted socket. | PAP's control plane is one more patch in the same style. |
| pikko-ipc | agentd's JSON-lines protocol, version 4, additive changes only. Tiers: just does it, asks first, off, user only. | PAP keeps the tier model and the additive-only rule. |
| `computer/action.rs` | A fixed list of screen actions. Targets are an element id or a point. | Element targets become node ids with named actions. |
| `computer/session.rs` | Limits of 40 steps and 10 minutes per session. | Same limits; steps get much cheaper. |
| `undo.rs` | btrfs snapshots where available, otherwise staged files and remembered settings. | Backs every PAP action that changes files. |

(The `computer/` files live in `core/pikko-agent/src/computer/`.)

Three limits drive this spec:

- **Every step is a picture:** the model reads a full screenshot even when
  one button changed.
- **No offline control:** the sub-project 2 plan dropped the on-device vision
  model, so with "This device only" on, look and do refuse.
- **Pull reads are slow:** the helper walks AT-SPI node by node, which the
  GNOME team itself calls inefficient (Prior art).

## Prior art

The accessibility world has already moved from pull to push; PAP takes that
model and adds what an agent needs and a screen reader doesn't: actions with
risk classes, stable keys, settle signals, permissions per app and undo.

| System | How it moves data | Take | Leave |
|---|---|---|---|
| AT-SPI next-generation proposal (GNOME) | Providers push full trees, then incremental updates; clients query a local copy and send requests only to act. | Push model, local hit tests, surface-relative coordinates, one tree per surface. | Still open on Wayland vs D-Bus. |
| AT-SPI 2 (today) | D-Bus, pull-based, often one property per call. The proposal says the high number of round trips is inefficient. | Role names, as a bridge for old apps. | Pull reads and absolute screen coordinates. |
| Newton (GNOME, June 2024 update) | Tree updates are part of the surface's committed state; the compositor passes them by file descriptor and stays the authority on focus. JSON today, via AccessKit. | Updates tied to frames, fd passing, compositor as the gate. | JSON on the hot path. Prototype, not merged. |
| AccessKit TreeUpdate | One update lists new or changed nodes; a changed node is sent whole; focus is sent with every update. | The update shape and the parent rules. | Resending whole nodes when one field changes. |
| Windows UI Automation | COM across processes; CacheRequest batches properties because one call per property is slow. | Control patterns as typed actions. | Caching bolted on to fix a pull design. |
| macOS Accessibility (AX) | Pull reads of AXUIElement attributes, with AXObserver notifications. Plutos's Mac assistant uses it today. | Named actions such as press. | Pull reads. |
| Skydive (OpenAI, 14 Dec 2026) | Sees live video of the screen; can draw annotations on screen. OpenAI's launch post says over 10 times faster than its older computer use. | On-screen teaching and live takeover by moving the mouse. | Pixels as the main input. |

The earlier Skydive comparison quoted 17 times faster from press coverage;
OpenAI's own pages say "over 10×" and give no frame rate. The capture method
behind the video is not published.

## Transport and encoding

PAP splits a small Wayland control plane, which decides who may talk to whom,
from a shared-memory data plane that carries tree frames in a compact binary
encoding.

```
  app (provider)                pikko-labwc                 pikko-input-helper            agentd
  ──────────────                ───────────                 ──────────────────            ──────
  plutos_agent_v1  ──get_scene/set_ring/commit──▶  checks rights,
  (normal socket)                                  passes ring fds ──(trusted socket)──▶  consumer
        │                                                                                    │
        └── memfd ring (tree frames) ───────────────────────────────────────────────────▶  reads, redacts,
                                                                                            merges, diffs
                                                                                              │
                                                     invoke ◀── compositor ◀── invoke ◀──────┤◀── invoke
                                                                                              └──▶ text diffs
```

Apps never talk to agentd directly: the compositor decides which rings the
helper may read, and only text diffs and invokes cross between the helper and
agentd.

### Control plane: `plutos_agent_v1` on pikko-labwc

- **Where:** a new pikko-labwc patch, served the same way as
  `pikko_toplevel_info_v1`. Apps bind the provider side on the normal socket;
  only the helper binds the consumer side, on the trusted socket.
- **Provider requests:** `get_scene(wl_surface)` returns a scene object for
  that surface. `scene.set_ring(fd, size)` hands over a sealed memfd.
  `scene.commit(seq)` is sent before `wl_surface.commit`, so tree state N
  belongs to frame N, as in Newton. A provider sends it only with a frame
  whose picture already shows that state: for a web page, once the page says
  it has drawn it. A tree may be a few frames late, never early, so a click
  never lands on something the student hasn't seen.
- **The shell's own surfaces:** windows are toplevels, but the dock, the menu
  bar, the app grid and the home screen are layer surfaces. Only
  `pikko-shell` gets a scene for these four, by the same program check as the
  admin side, and for no other layer surface. The consumer hears the
  surface's name and its place on screen, before the commit it belongs to;
  the scene goes when the surface is not shown. Their rights are fixed at see
  and see text, so nothing can press them this way. What goes wrong with one
  of them ends that scene, never the shell's connection.
- **Provider events:** `observed(bool)` says someone is subscribed, so apps
  build trees only when needed. It never says who. `invoke(...)` delivers an
  action; `teach_anchor(...)` asks where a node is now.
- **Consumer side:** the compositor passes the helper each permitted
  provider's ring fd, plus surface geometry, stacking and focus. The
  compositor never parses tree data, which keeps the patch small. The
  helper's `invoke` names a scene handle the compositor announced to it,
  subscribed or not (see Permissions per app for when it is refused).

### Data plane: one ring per surface

- **Ring:** single producer, single consumer, in a memfd sealed against
  growing and shrinking. An eventfd wakes the helper. Default size 256 KB per
  surface (estimate, to be tuned).
- **Overflow:** the provider never blocks. If the ring is full it drops
  frames, sets a resync flag, and writes a full snapshot on its next commit.
- **Helper to agentd:** length-prefixed frames on a second socket pair beside
  today's fd 3, so the existing JSON-lines protocol keeps working.

### Encoding

Frames use Protocol Buffers with packed numbers and a per-ring string table,
so repeated words such as role names and app labels are sent once.

| Option | Size | Untrusted input | Libraries for Rust, C and C++ | Verdict |
|---|---|---|---|---|
| JSON (Newton, pikko-ipc) | Large | Safe to parse | Everywhere | Debug mirror only |
| Protocol Buffers | Small, varints | Decodes into checked structs | prost, protobuf-c, nanopb, upb | Chosen |
| FlatBuffers or Cap'n Proto | Small, zero copy | Needs a verifier pass on every frame | Good | Zero copy matters little when frames are hundreds of bytes |
| postcard or bincode | Smallest | Safe | Rust only | Rules out GTK and Qt toolkits |

Every frame starts with a fixed 28-byte header: magic `PAP1`, schema version,
frame kind, sequence number, base sequence number and body length. A frame
whose base doesn't match the helper's copy is dropped and triggers a resync.
`pikko pap dump` prints any ring as JSON for debugging.

## Live UI tree and change stream

Each surface has one tree. The agent gets one snapshot, then a stream of
small diffs, and waits on the app's own busy and idle signals instead of
sleeping and looking again.

### Node

| Field | Type | Notes |
|---|---|---|
| id | u64 | Unique per surface for the node's lifetime. Never reused for the life of the surface: a node keeps its id while it is observed, unobserved and observed again, and an id that named one node never names another. (The helper still takes every node as new after a snapshot, as a guard: its own ids change then.) |
| key | string, optional | Stable meaning set by the app, such as `save` or `export.pdf`. Same in Tamil and English and across layout changes. |
| role | enum | Button, text field, list item, canvas and so on, with a raw string for unknown roles. |
| name, description | string | The visible label, in the student's language. |
| value | string or number | Text field contents, slider value. Never sent when secure is set. |
| states | bit set | Enabled, focused, selected, checked, expanded, busy, offscreen, secure, required, invalid, see only. See only is set by the app on a part the agent may read but never act on (Settings' pages, the assistant's own approvals); it covers everything under that node. |
| bounds | i32 rectangle | Relative to the surface, as in the GNOME proposal. The helper adds window position. |
| children | list of ids | In reading order. |
| actions | list of action ids | What can be done to this node (Named actions). |
| relations | list | Labelled by, controls, error message for. |
| text | optional | Selection and caret, plus line ranges for long text. |

### Frames

- **Snapshot:** the full tree of a surface. Sent first and after any resync.
- **Diff:** upserted nodes, removed ids, new focus. Unlike AccessKit, an
  upsert carries only the fields that changed, plus the node id. A change
  too big for one frame (scrolling a long page moves every node) is sent as
  consecutive diff frames marked `more` until the last. The reader:
  1. holds the frames marked `more` and applies them, with the next frame
     not marked `more`, as one change, checking the tree only then;
  2. drops the held frames and asks for a snapshot on a base sequence gap
     among them, as for any gap;
  3. drops the held frames when a snapshot, or any frame that is not a
     diff, arrives for that surface while it holds them.
- **Text delta:** an insert or delete range inside one node's value, so
  typing in a long essay doesn't resend the essay.
- **Settle:** the app reports busy or idle for the surface. A page load, a
  save or a network call sets busy. In test builds an idle frame also says
  when it was sent (`test_sent_unix_us`), for the stage 4 benchmark only
  (ADR-0038). Providers MUST NOT set it; consumers ignore it outside test
  builds.

### What agentd subscribes to

- **Scope:** the focused window, a named app, or every permitted surface.
- **Shape:** depth limit, roles to skip, and viewport only, so a 5,000-row
  sheet sends the visible rows plus a count.
- **Wait-for:** a condition the helper checks on its own copy, such as "node
  save is enabled" or "settled for 150 ms". agentd is woken once when it's
  true or the timeout passes. This removes the look-again loop.

### What the model sees

agentd turns the diff into a short outline line per changed node before each
model call, for example `~ [save] button "Save" enabled`. Unchanged parts of
the screen are not resent; the model holds them from earlier steps, and
agentd sends a fresh compact outline every few steps or when focus moves to a
new window.

## Named actions

Apps register what they can do once per surface, and the agent calls those
actions by id; a click at a point is only the last resort.

### Two kinds

- **Standard verbs** that every node may offer: `press`, `focus`,
  `set_value`, `select`, `expand`, `collapse`, `scroll_into_view`,
  `scroll_by`, `context_menu`.
- **App verbs** registered with a dotted name, such as `doc.export_pdf`,
  `mail.send` or `sheet.insert_row`. They can be called without a node, which
  is how the agent skips menu hunting.

### Action descriptor

| Field | Notes |
|---|---|
| id | `press` or an app verb name. |
| label | Shown on approval cards, in the student's language. |
| params | A small typed list: string, number, boolean, one of a set, or a file token issued by Plutos. No raw paths, the same rule as the app bridge today. |
| risk | `read`, `change`, `send`, `delete` or `spend`. |
| undo | `app` (the app returns an undo token), `files` (Plutos snapshots first) or `none`. |
| shortcut | The key the app binds, so the fallback can type it. |

### Calling an action

1. agentd sends `invoke` with a request id, the node or app verb, the params,
   the change id and an optional wait-for condition.
2. agentd's rules decide the tier first. The tier uses the higher of the
   app's risk and Plutos's own judgment, so an app can't mark Send as read to
   skip asking.
3. If the tier is asks first, the student sees the card and approves before
   the invoke leaves agentd.
4. The helper passes the invoke to the compositor, which delivers it to the
   surface that owns the node.
5. The app replies with done, refused or failed, the sequence number of the
   frame that shows the result, and an undo token if it has one.
6. If the app doesn't answer within 2 seconds (estimate), or the node has no
   matching action, the helper may fall back to virtual input at the node's
   bounds or its shortcut, as today, within these limits:
   - A node read through the AT-SPI bridge has an invoke when the app offers
     a matching AT-SPI action (`DoAction`, `SetTextContents`, `Value`,
     `GrabFocus`). These don't pass through the compositor, so the helper
     checks the app's `act` right, the lock, the rate limit and that the node
     is still what was judged, before each one. Any other bridge node goes
     straight to the fallback, with no wait.
   - An invoke that timed out may still have happened, so after a timeout
     only a read action falls back. A change action answers failed: "It
     didn't answer in time; it may or may not have happened."
   - Send, delete and spend actions never fall back to input, after a
     timeout or otherwise. The session hands over to the student instead.
   - In text mode, no fallback, click or typing ever lands in a see-only
     node or anywhere in a Settings window. The helper refuses it in plain
     words, and a click on a point inside a see-only node is refused rather
     than turned into a named action. The screenshot loop is not covered:
     its clicks and typing in Settings work as they did before PAP.
   - Before any fallback the helper checks for the student's own mouse or
     keyboard input since the step began. If there was any, the session
     pauses and nothing is clicked.

A named action never moves the student's pointer or steals focus, so the
student can keep typing in another window while the agent works. Using the
physical mouse or keyboard still pauses the session, through
`pikko_input_activity_v1`.

## Permissions per app

The student grants each app five separate rights, and the compositor enforces
them by deciding which ring fds the helper ever receives.

| Right | Lets the agent | Default for built-in Plutos apps | Default for other apps |
|---|---|---|---|
| see | Read the tree: roles, labels, states, bounds | On | Ask on first use |
| see text | Read values of text fields and documents | On | Ask on first use |
| act | Invoke actions and send input | Asks first, by tier | Ask on first use |
| pixels | Use the pixel fallback on this app | Off | Off until granted |
| teach | Draw teaching overlays over this app | On | On |

- **App identity:** the compositor names a surface's app from the cgroup of
  the client's process, with the same rule as the helper's window matching
  (`scope_app_id`): Flatpak and other app scopes, Snap scopes, and
  `app-<launcher>-<id>@<random>.service` units. The dock starts each app in
  `app-pikko-<desktop id>@<8 hex>.service`, so a dock-launched app is named
  by its desktop id. The process is the one that connected to the
  compositor: a client whose socket is passed to another process keeps the
  connector's identity.
- **What identity is worth:** a sandboxed app (Flatpak, Snap) can't choose
  its unit, so it can't claim another app's id. An unsandboxed app runs
  with the student's full rights and can start itself in a unit of any
  name, so its identity is not proof. PAP identity guards against sandboxed
  apps; it is not a sandbox.
- **Never readable:** the lock screen, password prompts and the shell's
  system prompts never become scenes in the compositor (session-lock
  surfaces and the lock and prompt layer namespaces). Apps on the NeverShow
  list, which today covers password managers and keyrings plus whatever the
  student adds in `never-show.toml`, have every right off and can't be
  granted: the shell sends their rights with the `never_readable` flag. The
  flag lasts only as long as the entry; `clear` or a later `set_rights`
  without it lifts it, and the compositor keeps no list of its own, so the
  shell is what enforces "never show can't be granted".
- **Protected-surface registry:** the compositor doesn't enforce it. The
  shell names its protected panes to agentd on each read, and the helper
  enforces them: `core/pikko-input-helper/src/pap/desktop.rs` shows each
  as an opaque pane with no children, and `logic.rs`'s
  `refuse_hidden_target` refuses every action on one.
- **Invoke:** the helper may invoke through any scene handle the compositor
  announced to it (`scene_added`); a subscription isn't needed. The
  compositor checks, at the moment of the invoke, that the scene is still
  there, the session isn't locked, the app has `act` and the scene has had
  fewer than 64 invokes in the last second; otherwise the helper gets
  `invoke_refused` with the reason. A payload over 4000 bytes is a protocol
  error.
- **Locked:** while the session is locked no invoke reaches any app and no
  `scene_committed` is sent; rings stay with the helper. On unlock each
  subscriber gets the latest seq latched meanwhile, and commits flow again.
- **Secure fields:** a node marked secure never carries its value. The helper
  drops the value even if a provider sends it, and blacks out those bounds in
  any pixel capture.
- **Fail closed:** a surface with no provider and no readable AT-SPI tree is
  hidden whole, as `walk.rs` does today.
- **Visible while looking:** the existing looking dot shows whenever any ring
  is being read, and the student can revoke a right from it mid-session.
- **Time-boxed:** grants made from a session prompt last for that session
  unless the student picks always.

Apps learn only that someone is observing, never who, and never what was
read. That lets them skip tree work when no one is watching, without telling
them which agent or task is running.

## Undo through snapshots

Every PAP action carries a pikko-ipc change id, and agentd picks the cheapest
undo that really works before the action runs, in this order.

1. **App undo token:** if the action's descriptor says `undo: app`, the app
   returns a token with its result. Undo sends the token back through invoke.
   This covers edits inside a document without touching the disk.
2. **File snapshot:** if the descriptor says `undo: files`, or the app has
   files open and the risk is change or higher, agentd takes a btrfs snapshot
   first, or stages the files where btrfs isn't available, using `undo.rs` as
   today.
3. **No undo:** the action's tier rises to asks first, and the card says it
   can't be undone. Send and spend actions are always here, because a sent
   message can't be pulled back.

To keep snapshots cheap, agentd takes one file snapshot per task and adds app
tokens per step, rather than snapshotting every click. A step whose app token
fails falls back to restoring that snapshot.

The history list shows each step with its change id and the app's own label
for it, so "Undo: Insert row in Marks.xlsx" reads the way the student would
say it.

## Fallback for apps that draw their own pixels

When a surface or a region has no useful tree, PAP sends only the pixels that
changed in that region, not the whole screen, and only to an app granted the
pixels right.

- **Canvas nodes:** a provider can mark part of its tree as a canvas node: a
  game, a drawing area, a video, a remote desktop. Everything around it stays
  a normal tree.
- **No provider and no AT-SPI:** the whole surface counts as one canvas node,
  so the agent's loop is the same either way.
- **Capture:** the helper uses `ext-image-copy-capture-v1` per surface. The
  compositor reports damage for each frame after the first, so the helper
  captures and encodes only changed tiles of 64 by 64 pixels.
  Until Plutos moves to wlroots 0.20 (which brings a toplevel capture
  source), a canvas is cut from its screen's masked picture (ADR-0039).
- **Rate:** driven by damage and capped, by default at 5 frames a second
  (estimate, to be tuned). It drops to zero when nothing in the canvas
  changes.
- **To the model:** the crop of the canvas, downscaled, with secure regions
  blacked out as today. With "This device only" on, canvas regions are
  described only by their tree context until an on-device vision model ships.
- **Acting:** canvas regions take point targets and virtual input, under
  today's rules for points.

A canvas node also tells agentd where pixels must still be read, so a mixed
app such as a slide editor sends a tree for its toolbar and pixels only for
the slide.

## On-screen teaching overlays

Teaching marks are pinned to node ids, not to screen positions, so an arrow to
Save follows the button when the window moves, scrolls or changes size, and
disappears when the button does.

- **Who draws:** the shell, on its own layer-shell surface above apps. The
  agent never draws into an app's window, and the overlay never takes clicks.
- **Marks:** `arrow(to node)`, `highlight(node)`, `note(text, near node)`,
  `steps([node, ...])` for a numbered path, and `clear`.
- **Staying in place:** the helper already holds every node's bounds from the
  change stream, and sends the shell new positions each frame. For canvas
  regions a mark can be pinned to a point inside the canvas instead.
- **Do it yourself mode:** the agent shows step 1 and waits with a wait-for
  condition on the student's own action, such as "node export.pdf was
  pressed". It moves to step 2 only when the student has done step 1, which
  suits learning Photoshop-style apps by hand.
- **Language:** notes use the student's language, and stable keys mean the
  same lesson works on a Tamil or English interface.
- **Rights:** drawing needs the teach right; reading the tree still needs
  see.

Skydive also draws annotations; the difference here is that marks are tied to
the meaning of a control, rather than to a spot in a picture of the screen.

## Versioning

PAP follows the rule pikko-ipc already uses: changes inside a major version
are additive only, so a 0.5 app keeps working with a 0.8 agent.

- **Wayland plane:** `plutos_agent_v1` grows by interface version, with since
  tags on new requests and events. A breaking change ships as
  `plutos_agent_v2` beside v1 for two releases.
- **Frames:** the header carries the schema version. New fields get new
  Protocol Buffers field numbers and are optional; old field numbers are
  never reused.
- **Hello:** on connect, provider and helper exchange a list of feature
  names, such as `text_delta`, `wait_for` or `teach`. Each side uses only
  what both list.
- **Roles and verbs:** unknown roles map to generic and keep their raw
  string; unknown verbs are offered to the model by label only, never run
  blind.
- **Bridge:** the AT-SPI bridge stays for apps that never adopt PAP, so
  nothing that works in 0.4.0 stops working.
- **pikko-ipc:** `PROTOCOL_VERSION` goes from 4 to 5 when agentd starts using
  PAP frames, with no change to existing messages.

The spec and its schema file live in the repo under `docs/design`, with a
conformance test app that every provider library must pass before a version
is called stable.

## Build path

The first stage needs no app changes and no compositor patch, so the speed
claim can be measured before the larger work starts.

1. **Text-first loop on today's AT-SPI reads.** The helper turns its existing
   reads into PAP nodes and diffs in memory; agentd sends the model the
   outline diff and asks for a screenshot only when the tree is thin. Measure
   tokens per step, steps per minute and success on the practice app against
   0.4.0.
2. **Native provider in Plutos's own apps and shell.** The built-in apps run
   as web UI in WebKitGTK, so a small library in `desktop/ui` can build nodes
   from the DOM and ARIA labels, add stable keys, and register app verbs
   through the existing app bridge.
3. **`plutos_agent_v1` and the memfd rings.** A new pikko-labwc patch, the
   helper as consumer, and Settings pages for the five rights.
4. **Wait-for and settle.** Busy and idle signals from built-in apps, and
   conditions checked in the helper.
5. **Teaching overlays.** Shell layer, node-pinned marks, do it yourself
   mode.
6. **Pixel fallback with damage tiles.** Canvas nodes and per-surface
   capture.
7. **Offline agent.** The on-device model drives built-in apps from diffs
   with "This device only" on.
8. **Outside toolkits.** A GTK 4 provider through an AccessKit adapter, then
   Qt; publish the spec and conformance app.

Stages 1 and 2 are where the first benchmark numbers come from; they should be
in hand before writing the compositor patch.

## Benchmarks

Calculated from the estimates in this spec, a PAP step with a cloud text
model takes about 0.9 seconds against about 5.5 seconds for the screenshot
loop, a 6 times gain, and reads about 12 times fewer tokens. Nothing here is
measured yet; stage 1 replaces these figures with real ones.

### What is measured

Baseline is the 0.4.0 screenshot loop (`pikko look` and `pikko do`) on the
practice app, on the 8 GB reference laptop, with the same model and the same
fixed task list for both paths. Each task runs several times.

| Benchmark | How it is measured | Target | Stage |
|---|---|---|---|
| Tokens per step and per finished task | Model input tokens, counting fresh outlines and screenshot fallbacks | At least 10 times fewer | 1 |
| Steps per minute | Wall-clock time per step, split into read, model call, action and settle | At least 5 times the screenshot loop | 1 |
| Task success rate | Tasks finished correctly out of tasks run | Not below the screenshot baseline | 1 |
| Fallback rate | Share of steps that used a point click, a shortcut or a screenshot | Zero guessed points when the target has a node | 1 and 2 |
| Offline task | One full task in a built-in app with "This device only" on | Pass | 7 |
| Bytes per step | Diff size against PNG size | Report only | 1 |
| Laptop cost | Helper CPU, memory and wakeups, idle and working | Idle unless something changes | 1 and 3 |
| Protocol overhead | Read, diff, outline and action delivery, without the model call | Under 10 ms per step | 3 |
| Snapshot time | Small, medium and 5,000-row trees | Report only | 3 |
| Ring overflow and resync | Count under heavy updates | Tune the 256 KB default | 3 |
| Invoke round trip | Time from invoke to the app's reply | Tune the 2 second timeout | 3 |
| Wait-for latency | Time from the condition turning true to agentd waking | Report against the look-again loop | 4 |
| Damage-tile capture | CPU cost at the 5 frames a second cap | Tune the cap | 6 |

### Calculated step budget

Milliseconds per step, as a range with the midpoint in brackets. All
estimates.

| Part of a step | Screenshot loop (0.4.0) | PAP, cloud text model | PAP, on-device model |
|---|---|---|---|
| Read the screen | 100 to 1,000 (550) | Under 1 (1) | Under 1 (1) |
| Redact, diff, build outline | Inside the read | 1 to 5 (3) | 1 to 5 (3) |
| Upload | 200 to 1,000 (600) | About 0 | 0 |
| Model call | 2,000 to 5,000 (3,500) | 300 to 1,000 (650) | 1,000 to 3,000 (2,000) |
| Deliver the action | 50 | 1 to 10 (5) | 1 to 10 (5) |
| Know the screen settled | 500 to 1,000 (750) | 150 to 350 (250) | 150 to 350 (250) |
| **Total** | **2,850 to 8,050 (5,450)** | **453 to 1,366 (909)** | **1,153 to 3,366 (2,259)** |

### Calculated results

At the midpoints above, with the range in brackets where it matters.

| Measure | Screenshot loop | PAP, cloud text model | Gain | Target |
|---|---|---|---|---|
| Time per step | 5.45 s | 0.91 s | 6.0 times (2.1 to 17.8) | 5 times |
| Steps per minute | 11 | 66 | 6.0 times | 5 times |
| Tokens per step | 1,500 | 125 | 12 times (5 to 40) | 10 times |
| Data per step | About 1 MB | About 500 bytes | About 2,000 times | None set |
| Time for a 40-step session | 218 s | 36 s | 6.0 times | None set |
| Tokens for a 40-step session | 60,000 | 5,000 | 12 times | None set |
| Protocol overhead per step | Not applicable | 9 ms, about 1% of the step | Not applicable | Under 10 ms |

Three things the calculation shows:

- **The model call decides the result.** It is about 70% of a PAP step with a
  cloud model (650 of 909 ms). The text diff saves seconds; the shared-memory
  ring saves a few hundred milliseconds.
- **Offline is slower than the 5 times target.** With the on-device model a
  step takes about 2.3 seconds, or 27 steps a minute, which is 2.4 times the
  screenshot loop. The offline target stays pass or fail, not speed.
- **Fresh outlines eat into the token gain.** If a 500-token outline is
  resent every 5 steps, the average rises to 225 tokens a step and the gain
  drops to 6.7 times, under the 10 times target. Outline size and how often
  it is resent need tuning in stage 1.

### Measured, stage 4

Scripted run on 19 December 2026, by `run_bench.sh --stage 4 --runs 5 --model script`:
- **Where:** a test computer of the project's (Intel Core i7-8750H, 31 GB), GitHub run 50512429290, debug builds. This is not the 8 GB reference laptop.
- **What:** every bench task, plus `notes-trip` in Notes on the PAP path: six actions a run (two New note presses, two titles, two appends), 5 runs. Notes's test build stamps each idle frame with when it was sent (`Settle.test_sent_unix_us`), and agentd logs the time from that frame to its wake. The practice pages send no idle frames: their settles are the helper looking again (Task 29's settle guess, a look every `settle_ms`).
- **The look-again loop before Task 29** (agentd's own looks every 50 ms, Task 5): the early bench of 17 December 2026 (run 50148381943), 54 PAP steps.

Notes's 29 settles fall in three groups. An idle frame that came during the wait (10) gives the wait-for latency itself. One that came after the action began but before the wait (17: Notes's verbs answer after their save, so the app was already idle when agentd asked) gives the action's tail plus the whole wait. Two settles had no idle frame. Under 20 values the table gives the largest, not a p95.

| Measure | Result |
|---|---|
| **Wait-for latency** (idle frame during the wait): the app's idle frame to agentd awake | p50 233 ms, max 287 ms (191 to 287), 10 settles |
| Of it, idle to stable: the app's last change after its idle frame | p50 30 ms, max 33 ms (0 to 33) |
| Of it, the 150 ms settle window | 150 ms |
| Of it, the rest: the frame to the helper, the helper's last look at Stop, lock and prompts, and the answer to agentd | p50 53 ms, 28 to 110 ms |
| Those waits, as agentd timed them | p50 219 ms, max 292 ms |
| Idle frame before the wait: idle frame to agentd awake | p50 208 ms, max 237 ms, 17 settles |
| Those waits, as agentd timed them | p50 157 ms, max 172 ms |
| Another app, no idle frame, the helper looked again (the practice pages, read through the bridge) | settle p50 199 ms, p95 519 ms, 137 settles |
| The look-again loop before Task 29 (agentd's own looks; early bench, older code, the practice pages) | settle p50 251 ms, p95 404 ms, 54 steps |

- The last two rows are other apps, and the last is older code too, so they are context, not a like-for-like comparison. A fair one is the same app both ways in the same build: Notes over its own ring against Notes read through the accessibility bridge. That is not measured yet.
- **`settle_ms` stays 150.** In Notes the app's tree stops changing at most 33 ms after its idle frame (10 samples), so the window still catches the redraw after an idle frame more than four times over. Only Notes is measured; Office's save and Files's operations are not in the bench yet.
- The rest after the window (p50 53 ms, up to 110 ms) is the largest part that isn't the window itself. Which hop takes it is not measured yet.
- "During the wait" means the helper first saw the idle frame during the wait, not that the app sent it then. In that group the median wait (219 ms) is shorter than the median idle to awake (233 ms): the median frame was sent about 14 ms before the wait began and was still on its way to the helper. So the rest includes that transit, some of it before the wait. Idle to stable, and the `settle_ms` decision, are not affected.
- Only test builds of the apps, the helper and agentd make or use the stamp (ADR-0038), so these numbers come from test builds only.
- The reference laptop run is still to do. It needs a test-hooks build of `pikko-app`, because only test builds stamp their idle frames.

### Measured, stage 7 (interim)

Offline run on 18 December 2026, by `t_pap_offline.sh`:
- **Where:** a container with no network, on a shared test server (AMD EPYC-Genoa, 8 threads, 9 GB). This is not the 8 GB reference laptop.
- **What:** "This device only" on, the task `notes-groceries` in Notes, read through Notes's own tree.
- **Model:** Qwen3-4B Q4_K_M on llama.cpp b12751, on the processor (pinned in `desktop/docker/rig/offline/model.lock`).

| Measure | Result |
|---|---|
| Offline task, scripted on-device model | Pass: it ends Done, makes no try to reach an address off the computer, and sends no picture |
| Offline task, real on-device model | 0 of 10 finished (both tool sets); not yet a fair figure, see below |
| Steps per minute, real model | 3.7 (9 tools) and 5.3 (every tool), against about 27 calculated |
| Model call per step | 15 s mean: prompt read at 20 to 35 tokens a second, answers at 5 to 7 tokens a second, on a shared server |
| Prompt tokens per step | About 1,700, of which 1,156 are fixed with 9 tools and 1,576 with every tool |

The 10 runs are not yet a fair test of the model, for two reasons, both fixed since:
- After Notes restarted, 9 runs read it through the accessibility bridge, so the model saw no Notes tree.
- In the run that read the tree, the model named nodes as `[notes.new] button`, which named nothing. Refs now resolve when they are followed by words.

The pass/fail run on the reference laptop (Task 39 step 5) is still to do.

Skydive is not a measured baseline, because OpenAI publishes no frame rate or
token figures. Its "over 10 times" claim is context only.

## Decisions

The nine open questions from the first draft are settled as follows, decided
15 Dec 2026. Anything marked tune is a default to measure in stages 1 and 3.

| Question | Decision | Why |
|---|---|---|
| Own schema or AccessKit's? | AccessKit's role set, PAP's own frames. | Shared roles make a GTK adapter cheap; own frames keep field-level diffs and stable keys. |
| Align with Newton? | Changed 17 Dec 2026: GTK apps are read through the AT-SPI tree they already publish, used better (`pap/gtk.md`, route C), because Ubuntu builds GTK without AccessKit. `pap-accesskit` stays for apps that use AccessKit directly. If Newton merges upstream, the helper reads Newton trees as a source. | Toolkits shouldn't need a second protocol. Actions, risk, keys and wait-for stay in PAP either way. |
| Apps that lie | For send, delete and spend actions, the approval card shows a crop of the real pixels at the node's bounds, and on-device text recognition checks the label where it is installed. Added 19 Dec 2026 (Task 36): the crop is for the person on their own computer, so it needs no pixels right; it is cut from today's screen capture with the same black-outs, taken only while the node is where the model's tree has it, kept in memory until the card closes, and never sent to a model, the phone, a log or the disk. A yes is for that node as it was; if it changes before the press, the person is asked again. **Known limit:** the app supplies both the node's bounds and the handler that runs on invoke. An app that draws an honest label and does something else in its handler is not caught: the crop proves what the button looks like, not what pressing it does. Risk words and asks-first still apply. | The student approves what is really on screen, not what the app claims. |
| Chromium and Electron apps | AT-SPI bridge with viewport-only reads and a depth limit. | Covers them now without a per-app integration. |
| XWayland apps | AT-SPI bridge where it answers, otherwise the pixel fallback with the pixels right. | No Wayland surface to attach a PAP scene to. |
| Long documents | Providers send full text plus text deltas; only lists and tables are viewport-only. The helper windows text for the model. | Keeps Orca's Say All working while the model reads only what it needs. |
| The Mac assistant | Stays on screenshots for now; revisit after stage 1. | Mac was ruled out of scope on 30 Nov in the sub-project 2 plan. |
| Ring size and frame cap | Keep 256 KB, 2 seconds and 5 frames a second as defaults; tune on the 8 GB reference laptop. | Estimates until measured. |
| Publishing | Publish the draft spec and schema early as an open proposal in the repo, under Apache-2.0 like the rest of Plutos. Call it stable once the stage 3 conformance app passes. | Open-source developers can build providers and tools alongside the core, and their feedback shapes v1 before it freezes. |

## Projects for open-source contributors

PAP is split so outside developers can each own a separate open-source
project, while the gate (helper, compositor patch, agentd rules) stays with
the Plutos core team.

| Project | What it builds | Can start after |
|---|---|---|
| pap-schema | The Protocol Buffers schema, generated Rust and C bindings, and `pikko pap dump` | Draft spec is published |
| pap-conformance | A test app and checker that every provider must pass | pap-schema |
| pap-gtk | A library a GTK app can link to add its own verbs, risks and undo | pap-conformance |
| pap-qt | Qt 6 provider | pap-schema |
| pap-web | Provider library for web apps, building nodes from the DOM and ARIA labels; also used by Plutos's own apps | pap-schema |
| pap-atspi-bridge | Faster AT-SPI bridge for Chromium, Electron and older apps, with viewport limits | Stage 1 |
| pap-lessons | Teaching lessons for popular student apps, written against stable keys | Stage 5 |

Each project needs a README that links this spec, a good first issue list,
and the conformance app in its CI.
