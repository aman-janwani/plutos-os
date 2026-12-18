# Protocol messages

> **Draft.** Read [what the protocol is](protocol.md) first. Where this page and [`pap-v1.proto`](../design/pap/pap-v1.proto) differ, the file is right.

Messages are [Protocol Buffers](https://protobuf.dev/) in the package `plutos.pap.v1`. Each one travels in a frame.

## The frame's header

Every frame starts with 28 bytes, little-endian:

| Bytes | Field | What it is |
|---|---|---|
| 0–3 | magic | `PAP1` |
| 4–5 | version | The schema's version |
| 6–7 | kind | Which message follows |
| 8–15 | seq | This frame's number, going up by one |
| 16–23 | base_seq | The frame that this one builds on |
| 24–27 | length | How many bytes follow |

## Kinds

| Number | Message | From | What it says |
|---|---|---|---|
| 1 | `Hello` | Both | Which features this side knows |
| 2 | `Snapshot` | App | The whole tree |
| 3 | `Diff` | App | What changed |
| 4 | `TextDelta` | App | Text put in or taken out of one node |
| 5 | `Settle` | App | Busy, or ready |
| 6 | `InvokeResult` | App | How an action went |
| 7 | `Activated` | App | Something was pressed, and whether a person did it |

Calling an action is the message `Invoke`. It doesn't travel as a frame: the compositor delivers it to the window that owns the node.

## Snapshot and Diff

A **snapshot** comes first, and again whenever the reader asks for one. It has the root's id, the nodes, the focus, and the actions that the app offers.

A **diff** has the nodes that changed (`upserts`), the ids that are gone (`removed`) and the new focus. An upsert carries the node's id and only the fields that changed.

Text that repeats, such as names and keys, is sent once in `new_strings` and then referred to by number. `0` is the empty text.

If a change is too big for one frame, send several with `more` set on all but the last. The reader applies them together. If the reader sees that a number is missing, it drops what it holds and asks for a snapshot.

## TextDelta

| Field | What it is |
|---|---|
| `node` | The node whose value changes |
| `start` | Where, in code points |
| `delete_len` | How many code points go |
| `insert` | What comes in their place |

## Describing an action

`ActionDescriptor`:

| Field | What it is |
|---|---|
| `index` | Its number. 1 to 9 are the standard verbs, and yours start at 100 |
| `id` | Its name, such as `doc.export_pdf` |
| `label_ref` | The label, by number |
| `params` | What it needs |
| `risk` | `read`, `change`, `send`, `delete` or `spend` |
| `undo` | `app`, `files` or `none` |
| `shortcut` | The shortcut, if there is one |

A parameter is a `string`, a `number`, a `boolean`, `one_of` a list, or a `file_token`. A token stands for a file that the person or Plutos picked. Your app never gets a path from the assistant.

## Invoke and InvokeResult

`Invoke` has a request id, the node if there is one, the action's number, the parameters, the id of the change that the person sees in the history, and a deadline.

Your app answers with `InvokeResult`:

| Status | Use it when |
|---|---|
| `done` | It happened. Give the number of the frame that shows it, and an undo token if you have one |
| `refused` | You won't do it, and nothing happened |
| `failed` | You tried, and it didn't work |

`message` is for the person, in plain words. Answer within 2 seconds. After that Plutos stops waiting, and says that it may or may not have happened.

## Limits

| | Limit |
|---|---|
| One frame | 64 KiB, and 2,000 nodes |
| One text in the table | 4,096 bytes |
| Texts in the table | 65,536 |
| A value | Over 32 KiB, send it as text deltas |
| An undo token | 256 bytes |

## Rules for whoever writes a library

- Never reuse an id while the window is open.
- Never send the value of a password field. Mark it `secure`.
- Send nothing while nobody is observing.
- Put `Settle` around anything slow, such as loading or saving.
- If you don't know a role, send the closest one and your own word beside it.
- Ignore fields and kinds that you don't know.
