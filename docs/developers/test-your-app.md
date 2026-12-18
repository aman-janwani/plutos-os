# Test what the assistant reads

`pikko pap dump` prints your window as the assistant can read it. You can look at it yourself, or make it part of your tests.

## By hand

```sh
pikko screen-access on
pikko pap dump --window "Shopping list" | jq -c '.[].nodes[] | {role, name, value}'
```

`--window` needs the whole title, exactly as it's shown. Without it you get every window that isn't hidden. [The screen as JSON](screen-json.md) explains each field.

## Find controls without a name

This prints every button, field and box that has no name. No output means that all of them have one.

```sh
pikko pap dump --window "Shopping list" | jq -c '
  .[].nodes[]
  | select(.role | IN("Button", "TextInput", "MultilineTextInput", "CheckBox",
      "Switch", "RadioButton", "ComboBox", "Slider", "SpinButton", "Link"))
  | select((.name // "") == "")'
```

## As a test that can fail

Save this as `check-names.sh`. It ends with an error if a control has no name, or if a name that you depend on is gone.

```sh
#!/usr/bin/env bash
set -euo pipefail
title="Shopping list"
must_have=("Item" "Add" "Delete ticked items")

nodes=$(pikko pap dump --window "$title" | jq -c '.[].nodes[]')

unnamed=$(jq -c 'select(.role | IN("Button", "TextInput", "CheckBox"))
  | select((.name // "") == "")' <<<"$nodes")
if [ -n "$unnamed" ]; then
  echo "These controls have no name:" >&2
  echo "$unnamed" >&2
  exit 1
fi

for name in "${must_have[@]}"; do
  if ! jq -e --arg n "$name" 'select(.name == $n)' <<<"$nodes" >/dev/null; then
    echo "No control is called \"$name\"" >&2
    exit 1
  fi
done
echo "All names are there"
```

Run it on a computer with the Plutos desktop, with your app open. The command needs a real session, so an ordinary build server can't run it.

## Without the Plutos desktop

Plutos reads the same accessibility tree as a screen reader. So the usual tools find most problems on any Linux desktop:

- Accerciser (`sudo apt install accerciser`) shows the tree of GTK and Qt apps.
- GTK's own inspector has an accessibility page. Start your app with `GTK_DEBUG=interactive`.
- For web pages and Electron, the accessibility panel of the browser's developer tools shows names and roles.
- Orca, the screen reader, says your names out loud. Turn your screen off and try to use your app.

## What to test by asking

Names are only half of it. Ask a connected assistant to do what your users do, and watch.

- Does it find the right control the first time?
- After it presses something, does it know that it worked? If it presses twice, your result isn't written anywhere it can read.
- Does Plutos stop before everything that sends, deletes or spends?
- Does anything private show up in what it says?

## Checklist

- [ ] Every button, field and box has a name.
- [ ] Two controls in one window don't share a name.
- [ ] Buttons that send, delete or spend say so in their name.
- [ ] Passwords and codes are in real password fields.
- [ ] Every result is written down in words.
- [ ] Everything works with the keyboard alone.
- [ ] The app reads well at 200% text size.
