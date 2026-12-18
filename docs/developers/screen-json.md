# The screen as JSON

What `pikko pap dump` prints. The shape follows the messages of the [Plutos Agent Protocol](protocol.md), which is a draft, so it can still change between versions.

## The outside

The output is a list. A large screen is split over several entries, so read all of them:

```sh
pikko pap dump | jq -c '.[].nodes[]'
```

```json
[
  {
    "seq": 1,
    "base_seq": 0,
    "kind": "snapshot",
    "root": 1,
    "focus": 7,
    "nodes": [],
    "actions": [],
    "new_strings": [],
    "documents": [],
    "more": false
  }
]
```

| Field | What it is |
|---|---|
| `root` | The id of the first node. Its role is `Desktop` |
| `nodes` | The parts of the screen |
| `focus` | The id of the part that has the keyboard, if there is one |
| `actions` | What can be done, by number. Nodes refer to these numbers |
| `more` | `true` when another entry follows |
| `kind` | Always `snapshot` here |
| `seq`, `base_seq`, `new_strings`, `documents` | Bookkeeping of the protocol. You can ignore it |

## A node

```json
{
  "id": 7,
  "role": "TextInput",
  "name": "Item",
  "value": "",
  "states": 3,
  "bounds": { "x": 18, "y": 48, "w": 340, "h": 34 },
  "actions": [1]
}
```

The numbers are examples. A field that has nothing to say is usually left out, so don't count on it being there.

| Field | What it is |
|---|---|
| `id` | A number for this part. It changes from one dump to the next, so don't store it |
| `role` | What kind of part it is. See [roles](roles-and-states.md#roles) |
| `role_raw` | The toolkit's own word, when Plutos doesn't know the role |
| `name` | What it's called. This is what your labels become |
| `description` | A longer explanation, if your app gives one |
| `value` | What a field holds, as text or a number. Never there for passwords |
| `states` | A sum of [states](roles-and-states.md#states) |
| `bounds` | Place and size in pixels, measured from the window's corner |
| `children` | The ids of the parts inside it, in reading order |
| `actions` | What can be done with it, as [numbers](roles-and-states.md#actions) |
| `key` | A name of your own that stays the same in every language |
| `row_count` | How many children there really are, when some were left out |
| `relations`, `text` | Labels, cursor and selection. Only from apps that speak the protocol |

## Keys

A window's key is `window.` followed by its app id, for example `window.org.example.ShoppingList`. That's the quickest way to see whether your app id is set.

Other parts get a key when your toolkit sets an accessible id (`AccessibleId` on AT-SPI). It's useful in tests, because a name changes when you translate your app.

## Windows you can't look into

A hidden window is in the list, with the state `1024` and nothing inside. If the window is on the private list it has no name either. [Limits and rules](limits-and-rules.md#windows-that-are-hidden) says why a window is hidden.

## How big it can be

A dump over 3 MB is refused: "The screen is too big to print at once." Use `--window`.
