# Apps the assistant makes

For something small and personal, people can ask their assistant to make an app: "Make me an app that counts my glasses of water." This page explains what such an app is and what it can do. You can read the code of one on your own computer, but you can't bring in one that you wrote yourself, and there's no way to share one yet.

## What it is

A made app is a small web page in its own window. Plutos asks the person before it makes one. Every version is kept, so the person can go back:

```text
~/.local/share/pikko/apps/<id>/
  current            the number of the version in use
  versions/1/
    app.json         what the app is called and what it may do
    index.html
    app.css
    app.js
  data/              what the app keeps, one file for each key
```

The three page files may be 1 MB together.

## `app.json`

```json
{
  "id": "water-counter",
  "name": "Water counter",
  "version": 1,
  "entry": "index.html",
  "capabilities": ["data", "notify"],
  "icon_letter": "W"
}
```

| Field | Rules |
|---|---|
| `id` | 3 to 40 lower-case letters, digits or dashes |
| `name` | 1 to 60 characters, on one line |
| `version` | 1 or more. It goes up with each change, so the person can go back |
| `entry` | Always `index.html` |
| `capabilities` | `data`, to keep its own data, and `notify`, to show notifications. There are no others |
| `icon_letter` | The letter on its icon |

A field that isn't in this table makes the file invalid.

## What the page can call

| Call | What it does |
|---|---|
| `await pikko.data.get(key)` | Gives the value kept under `key`, or `null` |
| `await pikko.data.set(key, value)` | Keeps any JSON value |
| `await pikko.data.list()` | Gives the keys, as an array |
| `await pikko.notify(text)` | Shows a notification |

```js
const glasses = (await pikko.data.get("glasses")) ?? 0;
await pikko.data.set("glasses", glasses + 1);
```

| Limit | |
|---|---|
| A key | 1 to 40 lower-case letters, digits, `-` or `_` |
| A value | 256 KB as JSON |
| Keys in one app | 200 |
| A notification | 1 to 200 characters, and one every 2 seconds |

A call that breaks a limit fails with an `Error` in plain words.

## What it can't do

There's no internet, no files and no other apps. The window's rules block the network, and Plutos also reads the code before it runs. It refuses an app that tries to:

- load scripts, pages, styles or pictures from an address;
- use `fetch`, `XMLHttpRequest`, `WebSocket`, `EventSource` or `sendBeacon`;
- run text as code, with `eval`, `new Function` or `import()`;
- open a window, or go to another address.

## If you want more than this

Then you want a [normal Linux app](tutorial.md). It can do everything, and you can give it to other people.
