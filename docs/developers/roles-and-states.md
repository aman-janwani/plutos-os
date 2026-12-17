# Roles, states and actions

The words and numbers you'll see in [the screen as JSON](screen-json.md).

## Roles

Plutos uses the role names of [AccessKit](https://accesskit.dev/). Your toolkit reports its own words over AT-SPI, and Plutos translates them.

| You use | AT-SPI says | The dump says |
|---|---|---|
| A window | `frame`, `window` | `Window` |
| A dialog | `dialog`, `file chooser` | `Dialog` |
| A warning | `alert` | `AlertDialog` |
| A button, or one that stays down | `push button`, `button`, `toggle button` | `Button` |
| A check box | `check box` | `CheckBox` |
| A switch | `switch` | `Switch` |
| A radio button | `radio button` | `RadioButton` |
| A field with one line | `text`, `entry` | `TextInput` |
| A field with several lines | `text` with the state `multi line` | `MultilineTextInput` |
| A password field | `password text` | `PasswordInput` |
| A list to choose from | `combo box` | `ComboBox` |
| A slider | `slider` | `Slider` |
| A number field | `spin button` | `SpinButton` |
| Text | `label`, `static` | `Label` |
| A link | `link` | `Link` |
| A heading | `heading` | `Heading` |
| A picture | `image`, `icon` | `Image` |
| A menu, and what's in it | `menu`, `menu item` | `Menu`, `MenuItem` |
| Tabs | `page tab list`, `page tab` | `TabList`, `Tab` |
| A list | `list`, `list item` | `List`, `ListItem` |
| A table | `table`, `table row`, `table cell` | `Table`, `Row`, `Cell` |
| A tree | `tree`, `tree item` | `Tree`, `TreeItem` |
| Progress | `progress bar` | `ProgressIndicator` |
| A status bar | `status bar` | `Status` |
| A web page | `document web` | `RootWebArea` |
| A drawing | `canvas`, `drawing area` | `Canvas` |
| A box that only holds others | `panel`, `filler`, `section` | `GenericContainer` |
| Anything else | | `Unknown`, with the original word in `role_raw` |

The whole table is in [`bridge.rs`](../../core/pikko-input-helper/src/pap/bridge.rs), in the function `pap_role`.

## States

`states` is one number. Add up the ones that are true: a field that's on and has the keyboard is `1 + 2 = 3`.

| Number | State | Meaning |
|---|---|---|
| 1 | enabled | It can be used |
| 2 | focused | It has the keyboard |
| 4 | selected | It's chosen, in a list for example |
| 8 | checked | It's ticked, or switched on |
| 16 | expanded | It's open |
| 32 | busy | Something is loading |
| 64 | offscreen | It's outside the visible part of the window |
| 128 | secure | It holds a secret. Its value is never given |
| 256 | required | The person has to fill it in |
| 512 | invalid | What's in it is wrong |
| 1024 | hidden | Plutos hid this window |
| 2048 | see only | It may be read, not used. Plutos sets this on some of its own parts |

To find everything that's ticked:

```sh
pikko pap dump | jq -c '.[].nodes[] | select(((.states // 0) / 8 | floor) % 2 == 1) | .name'
```

## Actions

The numbers 1 to 9 always mean the same.

| Number | Name | Meaning |
|---|---|---|
| 1 | `press` | Press it |
| 2 | `focus` | Give it the keyboard |
| 3 | `set_value` | Put a value in it |
| 4 | `select` | Choose it |
| 5 | `expand` | Open it |
| 6 | `collapse` | Close it |
| 7 | `scroll_into_view` | Scroll until it's visible |
| 8 | `scroll_by` | Scroll by an amount |
| 9 | `context_menu` | Open its menu |

For an app that Plutos reads over AT-SPI you'll see 1, 2, 5 and 6. A part without any action can still be clicked: in version 0.4.1 the assistant uses the mouse and keyboard for everything.

Numbers from 100 belong to an app that speaks the [protocol](protocol.md) and offers commands of its own.
