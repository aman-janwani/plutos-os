# How the assistant uses your app

This page explains what happens between "Add milk to my shopping list" and milk being on the list. It's background. You don't need it to make a good app.

## Who does what

Four programs take part. None of them is yours to install or configure.

| Part | What it does |
|---|---|
| **The assistant's model** | Chooses the next step. It runs where the person decided: on a service they connected, or on their own computer |
| **agentd** | Plutos's own service. It holds the rules, asks the person, and keeps the history |
| **The input helper** | Reads windows, and presses and types. Only the helper can do this, and it does nothing unless agentd asks it to |
| **Your app** | Draws its window and offers its names, as it would for a screen reader |

The model never touches your app. It can only say what it would like to do, and the rules decide.

## One step

1. **Read.** The helper reads the windows on the screen through the accessibility bus (AT-SPI). It hides what must stay hidden, then passes on the rest.
2. **Choose.** The model gets the person's request, what was read, and the steps so far. It answers with one action, such as "click this button" or "type this text".
3. **Judge.** agentd looks at the action and at what it's aimed at. It can allow it, ask the person, hand over to the person, or refuse.
4. **Act.** The helper checks again that the button is still there, then clicks or types, as a mouse and keyboard would.
5. **Read again.** What changed on the screen tells the model whether it worked.

This goes on until the job is done, or until the assistant gives up and says why.

## What the model gets

In version 0.4.1 the model gets two things at every step: a picture of the screen with the private parts covered, and a list of the elements in it. A line of that list has an element's role, its name, where it is, and which window it's in.

There's a newer way, in which the model mostly gets text: an outline of the windows, and after that just the lines that changed. A picture is added only when the text isn't enough. It's built, and switched off by default while it's tested. It reads the same names, so there's nothing for you to do twice. `pikko pap dump` shows the tree that this newer way uses.

## Why names matter this much

With a name, the assistant picks "Add" from a list. Without one, it has to find a plus sign in a picture and guess where its middle is. A guess is slower, costs the person more, and is wrong more often.

Names also carry the safety rules. Plutos decides whether to ask the person by reading what a button is called. A button without a name can't make it ask.

## What an assistant can do in your app

It can click, double-click, right-click, drag, scroll and type, and press these keys:

- Enter, Tab, Shift+Tab, Escape, space, Backspace, Delete
- the arrows, Home, End, Page Up, Page Down
- Ctrl with C, V, A, F, T, W or Z

Every other shortcut is refused. So if something in your app can only be reached with Ctrl+Shift+K, give it a button or a menu entry too.

## When a person steps in

If the person moves the mouse or types, the assistant pauses. They can stop it at any time. Your app may therefore be left halfway through something, the same as when a person walks away from it.
