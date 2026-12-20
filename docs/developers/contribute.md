# Help build it

Plutos is open source, under Apache 2.0. These are the parts where one person can make a real difference.

## The protocol's libraries

The [Plutos Agent Protocol](protocol.md) needs a library for each toolkit. Each is meant to be an open-source project with an owner of its own. The safety checks stay in Plutos.

| Project | What it does | Start when |
|---|---|---|
| **pap-gtk** | A library a GTK 4 app can link to add its own commands, risks and undo. Plutos already reads GTK apps through the accessibility tree they publish (AT-SPI), as [gtk.md](../design/pap/gtk.md) explains | Now |
| **pap-qt** | The same for Qt 6 | Now |
| **pap-web** | The same for web pages and Electron, from the page's own structure and ARIA labels. Plutos's own apps use a first version | Now |
| **pap-conformance** | A test app and a checker that every library has to pass | Now |
| **pap-atspi-bridge** | Reads Chromium, Electron and older apps faster | Now |
| **pap-lessons** | Lessons that show people how to use an app, step by step | Later, once hints can be drawn over apps |

The message format can still change, so agree on the first step with us before you write a lot of code.

**Before you start:**

1. Read the [specification](../design/2026-12-15-plutos-agent-protocol.md) and the [message format](../design/pap/pap-v1.proto).
2. [Open an issue](https://github.com/plutos-operating-system/plutos-os/issues/new) that says which one you'd like. That way two people don't build the same thing.

## Comments on the draft

The best time to change the protocol is now. If you make a toolkit, an app or an accessibility tool and see something that won't work, [open an issue](https://github.com/plutos-operating-system/plutos-os/issues/new). A problem with a concrete example helps more than a general opinion.

## Apps that Plutos still needs

[Issue 73](https://github.com/plutos-operating-system/plutos-os/issues/73) lists the apps that we'd like to have and that nobody is working on.

## This documentation

It's in [`docs/developers`](https://github.com/plutos-operating-system/plutos-os/tree/main/docs/developers), in Markdown. Fix a mistake with a pull request, or just tell us about it. If you change a number or a list of words, `tools/check-dev-docs.py` checks it against the code.

## How we work

[CONTRIBUTING.md](../../CONTRIBUTING.md) explains how to build Plutos, run its tests and send a pull request.
