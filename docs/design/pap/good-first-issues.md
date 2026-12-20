# PAP: good first issues

Small tasks for each of the [contributor projects](README.md#projects-for-contributors),
for a first pull request. This is a list only: none of them is filed on
GitHub yet. To take one, [open an issue](https://github.com/plutos-operating-system/plutos-os/issues/new)
that names it, so two people don't do the same one.

Read the [spec](../2026-12-15-plutos-agent-protocol.md) and the
[schema](pap-v1.proto) first.

## pap-schema

- **A reader for ring captures.** `pap-conformance --raw FILE` writes every
  frame it reads as `[u32 length, little-endian][frame]`. Add an example to
  `core/pap-schema/examples/` that reads such a file and prints each frame
  as JSON, with `pap_schema::decode_frame` and `pap_schema::frame_to_json`.
- **C bindings for every C provider.** The protobuf-c bindings and their
  generator are in `desktop/pap-qt` (`src/pap.pb-c.*`, `regen.sh`), the Qt
  plugin's folder and their only user today. Propose a place for them beside
  the Rust code, so another C or C++ provider can use them too.

## pap-conformance

- **`--only NAME`**, to run one scenario while you work on a provider.
- **A scenario for split diffs:** frames marked `more = true` must be
  applied as one change (spec, Frames).
- **A scenario for `settle`** (busy and idle), once a provider reports it.

## pap-gtk

- **Propose the API.** GTK has no public way to read a widget's accessible
  name or states, so this library is for an app's own developer to link
  ([`gtk.md`](gtk.md), "Also looked at"). Open an issue with the calls a
  GTK 4 app would make to register an app verb with its label, params, risk,
  undo and shortcut (spec, Action descriptor).

## pap-qt

- **A README for `desktop/pap-qt`.** It should link the spec, say how to
  build the plugin (the commands are at the top of its `CMakeLists.txt`), and
  say how `desktop/docker/cc-tests/t_pap_qt.sh` runs the conformance app on
  it.

## pap-web

Both come from the known limits in [`web-limits.md`](web-limits.md), "Other
limits". The code is in `desktop/ui/src/lib/pap`.

- **Labels inside shadow roots.** `aria-labelledby` and `aria-describedby`
  that point inside a shadow root are not followed.
- **Presses inside shadow DOM.** A person's press inside shadow DOM is not
  reported as `activated`.

## pap-accesskit

- **Try a winit app.** An app on libwayland's backend (winit's
  `wayland-dlopen`) must call `adapter.after_read()` after each read of its
  socket. This has not been tried with a winit app in the rig yet
  ([`core/pap-accesskit/README.md`](../../../core/pap-accesskit/README.md),
  "Wayland backends"). Try it and report what happens.

## pap-atspi-bridge

- **Measure a long page.** One read of the bridge looks at no more than
  20,000 nodes, 64 levels deep, for no longer than 5 seconds
  (`core/pikko-input-helper/src/pikko/read_plan.rs`). Measure how many nodes
  and how long a read of a long page in Chromium or an Electron app takes,
  and report the numbers in an issue. The spec's answer for these apps is
  viewport-only reads with a depth limit (spec, Decisions).

## pap-lessons

- **A first lesson on paper.** Pick a built-in app whose controls carry
  `data-pap-key` keys (Clock, Notes or Settings, in `desktop/ui/src/apps`).
  Write a short lesson as a list of steps, each naming the key of the control
  to use. Try the same task with `pikko do --show-me`, and report any step
  where the mark points at the wrong control.
