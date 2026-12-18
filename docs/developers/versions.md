# Versions and changes

This documentation describes version **0.4.1**, released on 17 December 2026.

## What you can rely on

Plutos is an early preview. This is how likely things are to change.

| | How steady it is |
|---|---|
| Accessibility names, launchers, notifications, tray icons | Steady. They're Linux standards, not ours |
| Asking before anything is sent, deleted or spent | Steady. It's a promise to people, and it can only get stricter |
| The words that make Plutos ask | The list will grow |
| `pikko pap dump` and its JSON | May change, and this page will say how |
| Made apps: `app.json` and `pikko.data` | Existing apps keep working |
| The Plutos Agent Protocol | Draft. Anything can change |
| The socket that `pikko` talks to | Private. Please don't use it |

Version numbers have three parts. While the first is 0, read this page before you update something that depends on Plutos.

## Changes that matter to app makers

### 0.4.1

- New command: `pikko pap dump` prints the screen as the assistant can read it.

## Older versions

The [releases on GitHub](https://github.com/plutos-operating-system/plutos-os/releases) have the notes for everyone.
