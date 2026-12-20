# Plutos Agent Protocol (PAP)

PAP lets an assistant read an app's window as a live tree of named controls,
and act on them by name.

- An app (a **provider**) sends the whole tree of a window once, then only
  what changed.
- The assistant calls an action on a node, such as `press`, or one of the
  app's own verbs, such as `doc.export_pdf`. It doesn't click at a guessed
  point.
- The app says when it is busy and when it is idle, so the assistant waits
  for that instead of looking again.
- Pictures of the screen are used only for parts that draw their own pixels,
  such as a game or a canvas.

PAP is part of Plutos, an open-source operating system. The protocol is a
**draft** and can still change. This is the best time to tell us what won't
work for your toolkit or app.

## What is where

| What | Where |
|---|---|
| The spec | [`docs/design/2026-12-15-plutos-agent-protocol.md`](../2026-12-15-plutos-agent-protocol.md) |
| The wire schema (Protocol Buffers, schema version 1) | [`pap-v1.proto`](pap-v1.proto) |
| The Wayland control plane, `plutos_agent_v1` | [`os/pikko-labwc/protocols/plutos-agent-v1.xml`](../../../os/pikko-labwc/protocols/plutos-agent-v1.xml) |
| PAP for websites | [`web.md`](web.md), and what its rules can't promise: [`web-limits.md`](web-limits.md) |
| PAP for GTK apps | [`gtk.md`](gtk.md) |
| An introduction for app developers | [`docs/developers/protocol.md`](../../developers/protocol.md), [`protocol-messages.md`](../../developers/protocol-messages.md) |
| Small tasks to start with | [`good-first-issues.md`](good-first-issues.md) |

## The code

| Crate or folder | What it is |
|---|---|
| [`core/pap-schema`](../../../core/pap-schema) | The schema's generated Rust code, the 28-byte frame header, the per-stream string table, snapshot parts, the shared-memory ring and the JSON debug mirror. |
| [`core/pap-tree`](../../../core/pap-tree) | The reader's copy of a window's tree, field-level diffs, and the outline lines the model reads. |
| [`core/pap-page`](../../../core/pap-page) | The contract between a web page's provider and its host, and the encoder from a page's frames to PAP. |
| [`core/pap-accesskit`](../../../core/pap-accesskit) | PAP for toolkits that already speak AccessKit. |
| [`core/pap-conformance`](../../../core/pap-conformance) | The checker every provider must pass. |
| [`desktop/ui/src/lib/pap`](../../../desktop/ui/src/lib/pap) | pap-web: the provider in Plutos's own apps, built from the DOM and ARIA labels. |
| [`desktop/pap-qt`](../../../desktop/pap-qt) | A Qt 6 provider plugin, with the schema's C bindings (protobuf-c). |
| `pikko pap dump` ([`core/pikko-cli`](../../../core/pikko-cli)) | Prints the screen as the assistant reads it, as JSON. |

## The wire format in short

The schema file explains each field. The main rules:

- Every frame is a fixed 28-byte header, then one Protocol Buffers message.
  The header holds the magic `PAP1`, the schema version, the frame kind, the
  sequence number, the base sequence number and the body length.
- Frame kinds: snapshot, diff, text delta, settle, invoke result and
  activated. A reader skips a kind it doesn't know.
- A diff carries only the fields that changed. A frame whose base doesn't
  match the reader's copy is dropped, and the reader asks for a fresh
  snapshot.
- Repeated words, such as role names, are sent once per stream through a
  string table.
- Every text offset counts Unicode code points, not bytes or UTF-16 units.
- A secure node's value is never sent.
- Invokes don't travel on the ring. They go from the reader to the
  compositor to the app, over `plutos_agent_v1`.

## Run the conformance app

`pap-conformance` checks a provider against 13 scenarios: the hello,
snapshots and diffs, diffs that carry only what changed, text deltas,
snapshot parts, overflow and resync, secure fields, invokes (on time, late
and unknown), no frames while nobody reads, ids that are never reused, and
unknown roles.
[`core/pap-conformance/README.md`](../../../core/pap-conformance/README.md)
lists each scenario, and the nodes and verbs a target window must have.

It reads a provider's ring the way Plutos does, so it needs a compositor:
a pikko-labwc built with test hooks, its trusted socket, and the see, see
text and act rights for the provider's app. The repository's test rig
(Ubuntu 26.04 in Docker) has all of this. From the repository root:

```sh
os/pikko-labwc/build-run.sh --test-hooks
chmod -R a+rwX desktop/ui          # the UI image runs as its own user
desktop/docker/ui-run.sh npm ci
desktop/docker/ui-run.sh npm run build:test
desktop/docker/rig-run.sh desktop/docker/cc-tests/run.sh pap_conformance pap_qt
```

`pap_conformance` runs the checker against pap-web, the Rust reference
provider and pap-accesskit. It also runs it against a reference with its
rules broken on purpose, which must fail. `pap_qt` runs it against the Qt
plugin.

To check your own provider, build the checker in the rig
(`cargo build --manifest-path core/Cargo.toml -p pap-conformance`) and run it
there, as `desktop/docker/cc-tests/t_pap_conformance.sh` does:

```sh
pap-conformance --provider CMD [--json] [--app-id ID] [--wait SECONDS]
```

It exits 0 only when every scenario passes. `--dump SECONDS` prints what a
provider sends without judging it.

The pack for web pages is `pap-conformance --web <url>` (test builds; Task 44g of
[PAP for web apps](../2026-12-17-pap-for-web-apps.md#task-44g-conformance-for-web-pages)); see
`core/pap-conformance/README.md`, "Web pages".

### In CI

[`.github/workflows/ci.yml`](../../../.github/workflows/ci.yml) checks PAP
in two places:

- **The `pap` job**, on every pull request that is not a draft and on every
  push to `main`: the unit tests of `pap-schema`, `pap-tree`, `pap-page`,
  `pap-accesskit` and `pap-conformance`, and a check that every generated
  copy is current: the schema's Rust code and C bindings, its frozen field
  numbers, and the TypeScript of `pap-page`'s contract. It runs no
  compositor.
- **The `os-labwc` job**, in full runs only (pushes to `release/**` and
  `integration-*` branches): every rig test, `pap_conformance` and `pap_qt`
  among them.

## Versioning

Inside a major version, changes are additive only, so an app built for an
older version keeps working with a newer Plutos.

- **Frames:** the header carries the schema version. It is the major version
  only (1 today), and an additive change doesn't raise it.
- **Field numbers:** every field and enum number is frozen in
  [`core/pap-schema/tests/frozen-fields.txt`](../../../core/pap-schema/tests/frozen-fields.txt),
  and a test fails if one is renumbered, renamed, retyped or removed. A new
  field gets a new number and is optional. A number is never reused, even
  after its field is removed.
- **Unknown data:** readers ignore unknown fields and enum values, and skip
  unknown frame kinds. None of these is an error.
- **Features:** when a provider connects, both sides list the features they
  support, such as `text_delta`, `snapshot_parts`, `wait_for`, `teach` or
  `canvas`. Each side uses only the features both list.
- **Roles and verbs:** an unknown role is read as unknown and keeps its raw
  string. An unknown verb is shown to the model by its label only, and is
  never run blind.
- **Wayland:** `plutos_agent_v1` grows by interface version, with `since`
  tags on new requests and events. A breaking change would ship as
  `plutos_agent_v2` beside v1 for two releases.
- **Stable:** a provider version is called stable only once it passes the
  conformance app.

### Changing the schema

1. Edit [`pap-v1.proto`](pap-v1.proto): new fields get new numbers.
2. Regenerate the Rust code:
   `PAP_REGEN=1 cargo test --manifest-path core/Cargo.toml -p pap-schema --test regen`.
   No system `protoc` is needed.
3. Freeze the new numbers:
   `PAP_FREEZE=1 cargo test --manifest-path core/Cargo.toml -p pap-schema --test frozen`.
4. Regenerate the C bindings: `desktop/docker/rig-run.sh desktop/pap-qt/regen.sh`
   (it needs `protoc-c`, which the rig has).
5. If you changed the page contract in `core/pap-page`, run its tests and
   commit what they write to `desktop/ui/src/gen/apps/`.

The `pap` CI job fails when any of these copies is stale.

## Licence

PAP, its schema, its crates and the conformance app are under the Apache
License 2.0, like the rest of Plutos. See [`LICENSE`](../../../LICENSE) and
[`NOTICE`](../../../NOTICE) at the top of the repository.

## Projects for contributors

PAP is split so that outside developers can each own a separate open-source
project. The gate stays with the Plutos core team: the input helper, the
compositor patch and agentd's rules. This table is copied from the
[spec](../2026-12-15-plutos-agent-protocol.md#projects-for-open-source-contributors).
The last column says where each one stands on `main` on 20 December 2026.

| Project | What it builds | Can start after | Where it stands |
|---|---|---|---|
| pap-schema | The Protocol Buffers schema, generated Rust and C bindings, and `pikko pap dump` | Draft spec is published | Can start now. The schema and the Rust code are in `core/pap-schema`, and `pikko pap dump` is in `core/pikko-cli`. The C bindings live in `desktop/pap-qt` for now. |
| pap-conformance | A test app and checker that every provider must pass | pap-schema | Can start now. The checker is in `core/pap-conformance`, with 13 scenarios. The pack for web pages is `--web <url>` (Task 44g), run by `desktop/docker/cc-tests/t_pap_web.sh`. |
| pap-gtk | A library a GTK app can link to add its own verbs, risks and undo | pap-conformance | Can start now. Not started. GTK apps are read today through the accessibility tree they already publish ([`gtk.md`](gtk.md)). Apps that use AccessKit directly can link `core/pap-accesskit`. |
| pap-qt | Qt 6 provider | pap-schema | Can start now. A first plugin is in `desktop/pap-qt`, and it passes the conformance app in the rig (`pap_qt`). |
| pap-web | Provider library for web apps, building nodes from the DOM and ARIA labels; also used by Plutos's own apps | pap-schema | Can start now. A first version is in `desktop/ui/src/lib/pap` and `core/pap-page`, and Plutos's own apps use it. Websites: [`web.md`](web.md). |
| pap-atspi-bridge | Faster AT-SPI bridge for Chromium, Electron and older apps, with viewport limits | Stage 1 | Can start now: stage 1 is merged. The bridge Plutos uses today is in `core/pikko-input-helper/src/pap/bridge.rs`. |
| pap-lessons | Teaching lessons for popular student apps, written against stable keys | Stage 5 | Can start now: stage 5 (teaching overlays) is merged, and so is the do-it-yourself mode (`pikko do --show-me`). No lessons are written yet. |

Each project needs a README that links the spec, a good first issue list,
and the conformance app in its CI.

Before you start on one, [open an issue](https://github.com/plutos-operating-system/plutos-os/issues/new)
that says which one you'd like, so two people don't build the same thing.
