# Actions that need a yes

When an assistant is about to press something that sends, deletes or spends, Plutos stops and asks the person. Your button's name is what tells Plutos. This page shows how to write names that work, and how to design the moment around them.

## The words that make Plutos ask

In version 0.4.1 Plutos asks before the assistant clicks a control whose name has one of these words in it:

| About | Words |
|---|---|
| Spending | `buy`, `pay`, `order`, `transfer` |
| Deleting | `delete`, `remove`, `erase`, `format`, `uninstall` |
| Sending and agreeing | `send`, `post`, `publish`, `confirm`, `submit`, `accept`, `agree` |

They are whole words, in capitals or not. "Send" and "Send now" count. "Sender" doesn't.

Pressing Enter or the space bar on such a button counts as a click. Pressing Enter also counts when the **window's title** has one of these words, for example "Send message".

This list will grow. Plutos's newer way of reading the screen, which is off by default, also asks about `purchase`, `checkout`, `discard`, `trash`, `reply`, `forward`, `share`, `upload` and `invite`.

## Write names that tell the truth

- Say what happens: "Delete 3 photos", "Pay €12.50", "Send to Ana".
- Don't use "OK", "Yes" or "Continue" for something that can't be undone.
- **Don't pick a softer word to avoid the question.** People stop trusting an app that does that, and it breaks the promise Plutos makes to them.

The reverse matters too. A button called "Order by date" makes Plutos ask about spending for no reason. "Sort by date" doesn't.

## What the person sees

Plutos shows what it's about to press and waits. If nobody answers within ten minutes, the answer is no. The assistant can't press the approval itself: Plutos's own windows can't be clicked by it.

Nobody can turn these questions off, not even in Settings.

## Offer a way back

Plutos can't undo what your app did when its button was pressed. Only your app can.

- Support Ctrl+Z. It's one of the few shortcuts an assistant may press.
- Move things to a bin before you delete them for good.
- Show an "Undo" button after a change, and leave it there long enough to be read.

## Ask again only when it helps

If your app also shows "Are you sure?", the person answers twice. That's fine for something serious. Give the second button a clear name as well, such as "Delete for good", so that Plutos can ask about the step that counts.

## Other languages

Plutos only knows these words in English today. In another language the assistant still reads your names, but the words don't make Plutos stop. Until that changes, an "Are you sure?" of your own is the safer choice in translated versions.

## Check it

1. Open your app, with an assistant that can use the screen.
2. Ask it to do the risky thing: "Delete the ticked items."
3. Plutos should stop before the button is pressed. Say no, and make sure that nothing changed.
