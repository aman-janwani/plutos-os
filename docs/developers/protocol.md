# Plutos Agent Protocol

> **This is a draft. Please don't build a product on it yet.** In version 0.4.1 it's switched off, only Plutos's own apps can speak it, and any part of it can change. The names you give your controls today will still count: the support planned for GTK, Qt and the web builds on them.

Names let an assistant press what's on the screen. The Plutos Agent Protocol (PAP) goes further. An app that speaks it tells Plutos what it shows, sends only what changed, and offers commands that need no clicking at all, such as "export as PDF".

This page explains the idea. [Messages](protocol-messages.md) has the details, and the [specification](../design/2026-12-15-plutos-agent-protocol.md) is the source of both.

## What it adds

| Today, through accessibility | With the protocol |
|---|---|
| Plutos asks your app for the whole window, again and again | Your app sends the window once, then only what changed |
| Plutos guesses when your app is done | Your app says when it's busy and when it's ready |
| The assistant clicks and types | The assistant calls an action, and the mouse doesn't move |
| Plutos reads words to find out how risky a button is | Your app says it, and Plutos still checks the words |
| Undo is up to the person | Your app can hand back a token that undoes the step |
| Names change with the language | Keys stay the same in every language |

## How it fits together

What your app shows travels through four parts to the model. An action travels back the same way.

1. **Your app** describes each window as a tree, and answers when an action is called.
2. **The compositor**, the program that draws the desktop, knows which process each window belongs to. So an app can only speak for its own windows.
3. **The input helper** receives the tree and drops what the assistant may not see.
4. **agentd** holds the rules, asks the person, and talks to the model.

Your app learns that someone is reading it. It never learns who, or what for.

## Trees

A tree is made of nodes: the same roles, names, states and actions as in [the screen as JSON](screen-json.md). Each node keeps its id for as long as it lives. You may also give it a **key**, such as `save` or `export.pdf`, that stays the same in every language and layout.

## Actions

There are two kinds.

- **Standard verbs** work on a node: `press`, `focus`, `set_value`, `select`, `expand`, `collapse`, `scroll_into_view`, `scroll_by`, `context_menu`.
- **App verbs** are your own, with a dot in their name: `doc.export_pdf`, `mail.send`, `sheet.insert_row`. The assistant can call them without finding a button first.

You describe each app verb once:

| You say | For example |
|---|---|
| Its id | `doc.export_pdf` |
| A label that the person will read | "Export as PDF" |
| What it needs | `quality`, one of `screen` or `print` |
| How risky it is | `read`, `change`, `send`, `delete` or `spend` |
| How it can be undone | `app`, `files` or `none` |
| Its shortcut, if it has one | `Ctrl+E` |

## Risk is checked twice

Plutos takes your word for the risk, and then reads the action's name, its label and the control it's on. The higher of the two counts. So `mail.send` marked as `read` still asks the person. `send` and `spend` can never be marked as something that can be undone.

## Undo

If you say `app`, return a small token with your answer. When the person wants the step undone, Plutos calls your undo action with that token. If you say `files`, Plutos keeps a copy of the files first. If you say `none`, the person is asked before the action runs.

## Rights

A person gives each app's window five separate rights: see it, see the text in it, act in it, use a picture of it, and draw hints over it. For apps that aren't part of Plutos, the first three are asked for the first time they're needed.

Password fields never carry a value, whatever an app sends. Private windows are never read.

## Versions

Inside a major version, the protocol only grows. Fields are added, never changed or reused, so an older app keeps working with a newer Plutos. Both sides say which features they know when they connect, and use only those that both have.

## Where it stands

| Part | State |
|---|---|
| The specification and the message format | Draft, open for comments |
| Reading any app through accessibility, in the protocol's shape | Built. It's what `pikko pap dump` shows |
| Plutos's own apps as the first to speak it | Built, switched off while it's tested |
| Other apps connecting | Not built |
| Libraries for GTK, Qt and the web | Not started. [You could build one](contribute.md) |

The specification has numbers for speed and cost. They're targets and estimates. We haven't measured them yet.
