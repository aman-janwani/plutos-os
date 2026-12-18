# What protects people

An assistant that can use a computer can also do harm with it: by mistake, or because some text on the screen talked it into something. This page explains what Plutos does about that, and where it stops. You'll design a better app if you know both.

## The rule behind everything

**The model proposes. Plutos decides. The person has the last word.**

The checks aren't instructions to the model, which it could forget or be talked out of. They're ordinary code that runs between the model and your app.

## Four answers

Plutos judges each step before it happens, and gives one of four answers.

| Answer | When |
|---|---|
| **Allow** | Reading, and everyday changes such as typing a note or opening a menu |
| **Ask first** | Anything that [sends, deletes or spends](risky-actions.md#the-words-that-make-plutos-ask), and anything typed into a terminal |
| **Hand over to the person** | Passwords, secret codes, card details, sign-in pages, and prompts that ask who you are |
| **Refuse** | Private windows, password managers, Plutos's own approval cards, keys that aren't on the list |

Nobody can turn the questions about sending, deleting and spending off. The person can switch screen access off altogether, and then the assistant sees and does nothing on the screen.

## What is kept from the assistant

- What's typed in password fields.
- Whole windows: private ones, password managers, apps the person added, and [anything that can't be read completely](limits-and-rules.md#windows-that-are-hidden).
- Everything, while the computer is locked or the person has switched screen access off.

## Where the protection ends

We'd rather you knew these than found them out.

- **It depends on honest names.** Plutos reads your button's name. If a button says "Next" and sends money, Plutos won't ask.
- **The words are in English.** In version 0.4.1 a button called "Löschen" doesn't make Plutos ask.
- **A model can misread.** It may press the wrong thing in good faith. That's what your undo is for.
- **It can't take back what your app did.** Plutos can undo its own changes to files and settings. What happened inside your app is for your app to undo.
- **Text can mislead a model.** It's told that words on the screen are information and not orders. That helps, and it isn't proof against everything.

## What we ask of you

1. Name things truthfully.
2. Use real password fields.
3. Offer a way back.
4. Never try to detect an assistant in order to steer it, and never put instructions for it in your app. Text like that is treated as an attack.

## Report a problem

If you find a way to make Plutos act without the person's yes, or to see something it should hide, please tell us in private. [SECURITY.md](../../SECURITY.md) says how.
