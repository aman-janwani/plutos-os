# PAP for web developers

You build a website. This page says how it works well with Plutos's assistant. You don't need to
know anything about Plutos first.

Plutos is an operating system with an assistant that can read a page in the browser and press its
buttons for a person, with the person's say-so. It reads the page the way a person sees it. It
does not run your scripts, load anything from you, or ask you to sign up. Everything below is
optional, and the attributes do nothing in other browsers, so you can always ship them.

## Good HTML first

Most of the work is plain HTML. Do this and the assistant can already use your page.

- Use a real `<button>` for a button and a real `<a href>` for a link. Not a `<div>` with a click
  handler.
- Give every field a `<label>`. Put the label's words on the screen.
- Put the words a person needs on the screen as text: names, prices, errors, warnings. Not in
  pictures, and not in a hidden element.
- Use headings, lists, tables and landmarks (`<nav>`, `<main>`) for what they are.
- Add ARIA only where HTML has no element for it. A control with no visible words (an icon button)
  needs an `aria-label`.
- Make a submit button submit a real `<form>` with a real address.

The assistant keeps what a person can see. A label meant for screen readers (`aria-label`, `title`,
`alt`) is used only for a control or a picture that shows no words, and Plutos marks it "not shown
on screen". If a control's name differs from the words on it, Plutos notes what the screen shows,
and the assistant asks before pressing it.

## The attributes

All are optional. They go on any element and cover everything inside it, except where noted.

| Attribute | What it does |
|---|---|
| `data-pap-key="save"` | Gives the element a name that stays the same in every language and layout, so a repeated job keeps working when your words change. |
| `data-pap-risk="send"` | Says that pressing this is risky: `change`, `send`, `delete` or `spend`. Plutos asks first. It can only raise the risk. It never lowers it (see below). |
| `data-pap-secure` | The part is never read: no value, no text, not even as a label for something else. |
| `data-pap-see-only` | The part can be read and scrolled, and never acted on. |
| `data-pap-omit` | The part is left out. The assistant is told that something was left out, so a page can't quietly hide a price or a warning from it. |
| `data-pap-canvas` | The element is drawn pixels (a slide, a game board). It is one node, and nothing inside it is read, apart from secure parts. A `<canvas>` and a `<video>` count without it. |
| `data-pap-no-title` | The `title` attributes (hover text) inside are never read. |
| `data-pap-no-value` | The field's value and caret are never read. |
| `data-pap-context-menu` | Says the element has a context menu, so the assistant can open it. |
| `data-pikko-protected` | Belongs to the Plutos shell, for its own cards and banners. On a website it works like `data-pap-omit`. You don't need it. |

### `data-pap-risk` can only raise

Plutos takes the highest of three things: what you wrote in `data-pap-risk` (on the element or on
anything around it), Plutos's own list of risky words, and the shape of the control. A button that
submits a form counts as `send`, except a plain search. So:

- `data-pap-risk="send"` on a button makes Plutos ask first, in any language.
- `data-pap-risk="read"` on a Send button changes nothing. A value Plutos doesn't know changes
  nothing either.

The attribute can't make a risky button look safe.

## What is never read

- **Hidden text.** Text a person can't see is dropped: transparent, tiny, clipped away, off the
  page, covered by something else, or too faint against its background. `hidden` and `aria-hidden`
  hide nothing from a person's eyes, and so don't hide anything from the assistant either. What
  shows is read. A placeholder is never counted as shown text.
- **Password fields, card fields and bank fields.** Passwords and one-time codes, card numbers,
  expiry dates, security codes, PINs and bank accounts. Plutos finds them by `autocomplete`, then by
  the field's name, id, label and the words around it, and by a value that looks like a card number.
  A field drawn as dots is treated as a password.
- **Closed shadow roots.** They show as one box that says a part can't be read. Open shadow DOM is
  read.
- **Frames.** A frame, from another site or your own, is one closed box. Nothing in it is read and
  nothing in it can be pressed. Card forms served in frames from payment companies stay out this way.
- **Anything you mark** with `data-pap-secure` or `data-pap-omit`.
- **Your cookies, storage, scripts and page source.** They are never collected.

Every word from your page reaches the model fenced as untrusted, with your site's name on the fence.
Words on a page are never orders. Sign-in, "verify you are human" and payment steps are handed to
the person.

Without the add-on, Plutos reads your page through Firefox's accessibility tree (the bridge, the
default since ADR-0043) with the same rules, as far as that tree can tell: secret fields by the same
words, labels without their field's text, no hover text or descriptions, and the page's words only
where their text attributes don't hide them and a masked picture of the screen, taken for that read
and never sent, shows each word. It can't see `data-pap-*` marks, and it reads words in paragraphs,
labels, headings, list items and table cells, not words put straight into a plain `div`. Details in
[web-limits.md](web-limits.md).

The filter that decides what a person sees can't catch every trick. The known gaps are listed in
[web-limits.md](web-limits.md). It is not the safety line: the assistant still asks before anything
risky, and it checks the control again at the moment of the press.

## Check your page

`pap-conformance --web <url> --report` prints what Plutos sees on your page: a node a line, with
its role, name, value and what it can do, and the marks Plutos puts on it (its shape, a name the
screen doesn't show, where a link or a form goes); then the controls with no name a person can
see, and what was left out (frames, closed shadow roots, `data-pap-omit` parts). `--json` gives the
same as one JSON object.

It came with Task 44g. It opens the socket Plutos's input helper uses for the browser, so it runs
from a test build of the checker (`cargo build -p pap-conformance --features test-hooks`, in
`core/`), with Firefox and Plutos's add-on installed (`pikko-browser`), and not while Plutos's
assistant is reading. It starts Firefox on your address; `--browser CMD` starts another command
instead, with the address as its one argument. An address must be `https`, or `http` on
`localhost`. Fix every control in the list of ones with no name: Plutos asks before it presses
one, and the person can't tell from the question what it is.

Without it, read the page as a person would: could someone who sees only the words on the screen
tell every control apart?

## More

- The design this page comes from: [PAP for web apps](../2026-12-17-pap-for-web-apps.md), sections
  3 (what you add), 6 (trust) and 11 (decisions).
- Limits of the rules for outside pages: [web-limits.md](web-limits.md).
- Licence: Apache-2.0. See the `LICENSE` file at the top of the repository.
