# Tutorial: a shopping list

You'll run a small GTK 4 app, see it as the assistant does, break it, mend it, and then ask an assistant to use it. At the end you'll know the five things that make an app work for people and assistants alike.

**You need** a computer running the Plutos desktop, and a little Python. The last step also needs an assistant connected in Settings that can use the screen.

The whole app is one file, [`examples/shopping-list/shopping_list.py`](../../examples/shopping-list/shopping_list.py). Plutos's own tests run it and read it, so what you see here is what it does.

## 1. Get it and run it

```sh
sudo apt install git python3-gi gir1.2-gtk-4.0
git clone --depth 1 https://github.com/plutos-operating-system/plutos-os.git
cd plutos-os/examples/shopping-list
python3 shopping_list.py
```

A window opens with a field, a button with a plus sign, and "The list is empty". Type `Milk` and press Enter. The status says "1 on the list, 0 ticked".

## 2. See it as the assistant does

Leave the app open. In a second terminal:

```sh
pikko screen-access on
pikko pap dump --window "Shopping list"
```

Find these parts in the output: a `TextInput` called "Item", a `Button` called "Add", a `CheckBox` called "Milk", and a `Button` called "Delete ticked items".

## 3. Read how each one got its name

**The field** has a label, and the label is tied to it:

```python
label = Gtk.Label(label="_Item", use_underline=True, xalign=0)
self.item = Gtk.Entry(hexpand=True)
label.set_mnemonic_widget(self.item)
```

The underscore also gives people a shortcut: Alt+I goes to the field.

**The plus button** shows only a picture, so it gets a name that nobody sees:

```python
add = Gtk.Button(icon_name="list-add-symbolic")
add.update_property([Gtk.AccessibleProperty.LABEL], ["Add"])
```

**Each item** is a real check box, not a picture of one. It knows its own name, and that it can be ticked:

```python
check = Gtk.CheckButton(label=text)
```

**The delete button** says what it does. The word "Delete" also makes Plutos ask the person first:

```python
self.delete = Gtk.Button(label="Delete ticked items", sensitive=False)
```

**The result** is written down. An assistant can't see that a row faded away, but it can read this:

```python
self.status.set_label(f"{len(rows)} on the list, {ticked} ticked")
```

## 4. Break it

Delete the line that begins `add.update_property`. Close the app, start it again, and print the window once more. There is no button called "Add" any longer, only a button without a name.

The button still looks the same to you. To an assistant, and to a blind person with a screen reader, it's now a button that won't say what it does.

Put the line back.

## 5. Ask for something

Open the assistant and type:

> Add milk and bread to my shopping list

It reads the field's name, types, and presses Add. Now tick one item and ask:

> Delete the ticked items

Plutos stops and asks you before that button is pressed, because its name has the word "Delete" in it. Say yes or no.

## 6. Put it in the launcher

From the example's folder:

```sh
install -D shopping_list.py ~/.local/bin/shopping-list
install -Dm644 org.example.ShoppingList.desktop -t ~/.local/share/applications
install -Dm644 org.example.ShoppingList.svg -t ~/.local/share/icons/hicolor/scalable/apps
```

Search for "Shopping list" in the launcher. If the app is listed but doesn't start, log out and in once: `~/.local/bin` may be new.

## What you learned

1. Tie a label to every field.
2. Name every button that shows only a picture.
3. Use real controls.
4. Say what a button really does.
5. Write down what happened.

## Next

- The same five things in Qt, on the web and in Electron: [Give everything a name](name-everything.md).
- More about step 5: [Actions that need a yes](risky-actions.md).
- Give your app to other people: [Publish your app](publish.md).
