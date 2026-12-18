# Quick start

See an app the way the assistant sees it. You need a computer running the Plutos desktop, and about five minutes.

## 1. Check your version

```sh
pikko pap --help
```

If it says `unrecognized subcommand 'pap'`, update Plutos first. You need 0.4.1 or later.

## 2. Let Plutos read the screen

```sh
pikko screen-access on
```

It answers `Screen access is on.` This is the same switch as the one in Settings. Turn it off again with `pikko screen-access off`.

## 3. Open an app and print it

Open any app, for example your own. Give its window's title exactly as the title bar shows it:

```sh
pikko pap dump --window "Shopping list"
```

You get the window as JSON. Nothing leaves your computer, and it needs no AI model. To see only the parts that matter, use `jq`:

```sh
sudo apt install jq
pikko pap dump --window "Shopping list" | jq -c '.[].nodes[] | {role, name}'
```

For the app in our [tutorial](tutorial.md), the lines that matter are:

```json
{"role":"Window","name":"Shopping list"}
{"role":"TextInput","name":"Item"}
{"role":"Button","name":"Add"}
{"role":"CheckBox","name":"Milk"}
{"role":"Button","name":"Delete ticked items"}
{"role":"Label","name":"1 on the list, 0 ticked"}
```

## 4. Look for what's missing

Go through your window and compare. Ask these questions of each button and field:

- **Is it in the list?** If it isn't, the assistant has to guess from a picture.
- **Does it have a name?** An empty name means that nobody told the computer what the part is for. [Give everything a name](name-everything.md) shows the fix.
- **Does the name say what happens?** "Delete 3 photos" does. "OK" doesn't. Plutos reads these words to decide [when to ask the person](risky-actions.md).

## Next

- Build the example yourself in the [tutorial](tutorial.md).
- Make the same check part of [your tests](test-your-app.md).
