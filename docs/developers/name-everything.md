# Give everything a name

An assistant finds your controls by their accessibility names. This page shows how to set them in GTK 4, Qt 6, and web pages or Electron.

Check your work at any time with [`pikko pap dump`](test-your-app.md).

## Fields

Tie the visible label to the field.

| Toolkit | How |
|---|---|
| GTK 4 | `label.set_mnemonic_widget(field)` |
| Qt 6 widgets | `label->setBuddy(field);` |
| Qt Quick | `Accessible.name: "Item"` |
| Web, Electron | `<label for="item">Item</label>` and `<input id="item">` |

A hint inside an empty field is not a name. It goes away when someone types.

If there is no visible label, name the field directly:

| Toolkit | How |
|---|---|
| GTK 4 | `field.update_property([Gtk.AccessibleProperty.LABEL], ["Search notes"])` |
| Qt 6 widgets | `field->setAccessibleName("Search notes");` |
| Web, Electron | `<input aria-label="Search notes">` |

## Buttons that show only a picture

| Toolkit | How |
|---|---|
| GTK 4 | `button.update_property([Gtk.AccessibleProperty.LABEL], ["Add"])` |
| Qt 6 widgets | `button->setAccessibleName("Add");` |
| Qt Quick | `Accessible.name: "Add"` |
| Web, Electron | `<button aria-label="Add">` |

Name what the button does, not what the picture shows: "Add", not "Plus".

## Several buttons with the same word

Ten rows that each have a "Remove" button give the assistant ten buttons with the same name. Say which one:

```html
<button aria-label="Remove milk">Remove</button>
```

Start with the word people see, so that someone who uses their voice can say it too.

## Things that can be ticked, opened or chosen

Use the toolkit's own control: `Gtk.CheckButton`, `QCheckBox`, `<input type="checkbox">`. It says what it is and whether it's ticked, without any work from you.

If you draw your own control, you have to say all of that yourself:

- **Web:** give it a role, a name, a state and a key to press it with.

  ```html
  <div role="checkbox" aria-checked="false" aria-label="Milk" tabindex="0"></div>
  ```

  Change `aria-checked` when it changes, and handle the space bar.
- **GTK 4:** set the `accessible-role` when you make the widget, and call `update_state` when it changes.
- **Qt 6:** write a `QAccessibleInterface` for the widget, or use the `Accessible` attached properties in Qt Quick.

## Results and messages

Show the outcome in words, in a place that stays: "Saved", "3 on the list, 1 ticked", "No internet. Try again."

On the web, `role="status"` also makes a screen reader say it:

```html
<p role="status">Saved</p>
```

A message that disappears after two seconds may be gone before the assistant looks again.

## Long lists

Plutos has to read a window completely, or it hides the window. So a table with a hundred thousand rows shouldn't put all of them in the window at once. Toolkits have a control that makes only the rows people can see: `Gtk.ListView` and `Gtk.ColumnView` in GTK 4, `QTableView` in Qt. On the web, draw only the rows near the visible part.

The numbers are in [limits and rules](limits-and-rules.md#reading-a-window).

## Electron

Plutos tells the desktop that an assistive program is running while it reads the screen, and Electron should then offer its names. If your window is still empty in the dump, start the app with this flag to see whether that's the reason:

```sh
your-app --force-renderer-accessibility
```

If it helps, switch it on in your app's code:

```js
app.setAccessibilitySupportEnabled(true);
```

## Language

Names are read in the language your app shows. Translate them together with the rest of your text. The words that make Plutos ask first are [English only](risky-actions.md#other-languages) for now.
