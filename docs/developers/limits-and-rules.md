# Limits and rules

The exact numbers and words in version 0.4.1, in one place. The other pages explain them.

## Words that make Plutos ask

Whole words in a control's name, in English, in capitals or not:

```text
send post publish buy pay order delete remove erase format uninstall
confirm submit accept agree transfer
```

The same words count in 23 other languages, Tamil and Hindi among them ([`risk_words.rs`](../../core/pap-tree/src/risk_words.rs)).

They count when the assistant clicks or drags the control, or presses Enter or the space bar on it. Enter also counts when the window's title has one of them. More in [Actions that need a yes](risky-actions.md).

On a web page, a button that submits a form counts as send whatever it says (a plain search doesn't), and so does a button with no words Plutos can read. On a page read through the accessibility bus, a button inside a form counts as send, because it may submit the form; any other button is judged by its words, as in apps. A click of any kind, and typing, Enter or Space on something that isn't a field, count as pressing what is there.

Anything typed into a page needs a yes too, unless it is word for word from what the person asked. Each word of the request counts as often as the person wrote it, across the whole task, and spaces alone never do. A phone can't say yes to a send, delete or spend on a web page: that is approved on the computer, which shows the real button.

## Words that hand over to the person

| Where | Words |
|---|---|
| In a field's name | `password`, `passcode`, `pin`, `card number`, `cvv`, `cvc`, `one-time code`, `verification code` |
| In a window's title | `sign in`, `log in`, `two-factor`, `2fa`, `captcha`, `verify you are human` |

A real password field always hands over, whatever it's called.

## Apps that run commands

Anything the assistant types into a terminal or a "Run" box needs a yes. Plutos knows them by a word in the app id, between dots or dashes:

```text
terminal console ptyxis kitty foot footclient alacritty konsole xterm uxterm
wezterm tilix terminator rxvt urxvt st krunner rofi wofi dmenu ulauncher fuzzel
```

If your app isn't a terminal, keep these words out of its app id. Otherwise every key press needs a yes. If it is one, use one of them.

## Windows that are hidden

A window is hidden from the assistant as a whole when any of these is true:

- Its title contains `Private` or `Incognito`, in capitals or not, or is a browser's private window title in any language the browser ships.
- Its app id is on the private list: 1Password, Bitwarden, KeePassXC, GNOME's Passwords and Keys, GNOME's Secrets, and what the person added in `~/.config/pikko/never-show.toml`. The assistant can't open these apps by name either.
- No app on the accessibility bus belongs to it, or more than one might.
- It couldn't be read completely.
- The accessibility bus can't be reached. Then every window is hidden.

Minimised windows aren't read at all.

## Reading a window

| | Limit |
|---|---|
| Parts looked at in one read, all windows together | 20,000 |
| Time for one read | 5 seconds |
| Levels, one inside another | 64 |
| Elements given to the model in one step | 400 |
| One dump | 3 MB |

A window that goes over one of the first three isn't read completely, and is hidden.

## Keys the assistant may press

```text
enter tab shift+tab escape up down left right space backspace delete
home end pageup pagedown ctrl+c ctrl+v ctrl+a ctrl+f ctrl+t ctrl+w ctrl+z
```

## Questions

A question waits for 10 minutes. After that the answer is no.

## Notifications

| | Limit |
|---|---|
| Title | 200 characters |
| Text | 1,000 characters, 8 lines |
| App name, button | 40 characters |
| Buttons | 3, besides the click on the notification |
| On screen at once | 3 |
| In the history | 200 |
| Shown for, unless you say otherwise | 5 seconds |

## Made apps

See [Apps the assistant makes](made-apps.md#what-the-page-can-call).

## Where these come from

| What | In the code |
|---|---|
| Words, keys, private list | [`rules.rs`](../../core/pikko-agent/src/computer/rules.rs) |
| Reading a window | [`read_plan.rs`](../../core/pikko-input-helper/src/pikko/read_plan.rs) |
| Which app a window belongs to | [`windows.rs`](../../core/pikko-input-helper/src/pikko/windows.rs) |
| Notifications | [`notify.rs`](../../desktop/shell-core/src/notify.rs) |
