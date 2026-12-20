# What the rules for outside pages can't promise

Plutos reads a website as a person sees it (`desktop/ui/src/lib/pap/outside.ts`, design
2026-12-17 section 6). It drops text it can't be sure a person sees. A filter built from CSS can
never catch every trick a page can play, so this page is not the safety line. The safety line is
section 6 itself: every word from a page reaches the model fenced as untrusted, a session that has
read a site asks before changing anything elsewhere, and agentd and the helper judge every action
on its own words, shape and risk (Task 44f). A lie that gets past this filter still meets those
gates.

These are the limits we know of, in plain words.

## Text that may still be read though nobody sees it

- **A field's words pushed out of the field.** The check looks at the field's own box. A page can
  push the value out of sight inside the field with a large `text-indent` or a huge padding on a
  narrow field. The value is still read.
- **Shrinking the check doesn't see.** Text is dropped when it is drawn smaller than half size by
  `transform` or `scale`, or when a line is under 4 px tall. `zoom` and `perspective` shrink text
  without counting toward that, so text drawn 4 to 6 px tall can still be read.
- **Paint order is guessed.** Whether one thing is drawn over another is worked out from hit
  testing. Elements that take no pointer, and positioned `::before` and `::after`, are checked by
  their boxes instead. A pseudo-element placed outside the box it is positioned in, or drawn by a
  shape the box doesn't show (a border image, a big shadow), may be missed.
- **Contrast is a number, not an eye.** Text needs a contrast of at least 2 with its ground. Text
  that passes can still be hard to read, and the check doesn't read pictures or gradients at all (it
  drops text on them instead).
- **Visibility can change with nothing to tell us.** A walk runs when the page's content changes, or
  when it scrolls or resizes. Fonts loading, a picture arriving or a change outside the read part of
  the page can change what shows without a walk. The tree catches up at the next change, and a press
  is always checked against the page as it is at that moment.

## Text that is dropped though a person sees it

The rule is: when Plutos can't be sure, it doesn't read. That drops:

- text outside the window, so the assistant scrolls to read more, as a person does;
- text on a gradient, a picture or a see-through background (many buttons and banners);
- text inside anything with a filter, a mask, a clip-path or a blend mode;
- text whose ground has rounded corners or a background-clip that doesn't hold it;
- text with any part covered, even by a sticky header, and text on more than 64 lines;
- text near a positioned `::before` or `::after` of an element around it;
- a label floating over a field that takes no pointer (a common design);
- a placeholder, which only ever names a field as "not shown on screen".

Such a control keeps a name from its label for screen readers, marked "not shown on screen", so
it can still be found and pressed with a question first.

## Other limits

- **Closed shadow roots** are certain only in the browser add-on (`openOrClosedShadowRoot`).
  Elsewhere a custom element with a box that shows nothing of its own children is taken to have
  one. A plain element with a closed shadow root is missed there.
- **Frames from the same site** are closed boxes in this version, like any other frame.
- **Labels inside shadow roots.** `aria-labelledby` and `aria-describedby` pointing inside a shadow
  root are not followed.
- **Presses by the person inside shadow DOM** are not reported as `activated`.
- **Marks travel in the description.** What Plutos says about a node is put in front of its
  description between brackets a page can't write. A field of its own in the browser's protocol
  (Task 44c) would be cleaner.
- **The press check needs the host's `expect`.** The add-on and the browser host must pass it with
  every invoke. Until they do, every press on an outside page is refused.
- **A page's own click handler** runs after the check. It can still change where its form goes at
  that moment. Section 6's gates on risk apply to that press as to any other.
- **Cost.** Each walk reads the computed style of every element once (and of their `::before` and
  `::after`), and hit-tests five points on every line in the window. This is measured in Task 44h.

## Through the bridge

Without the add-on (ADR-0043's default), the helper reads a page through Firefox's accessibility
tree (`core/pikko-input-helper/src/pap/bridge.rs`, Task 44g). That tree can't say what a person
sees, so the bridge fails closed:

- **Words are read only where a picture shows them.** A paragraph's, label's, heading's, list
  item's or table cell's own words (its value, so the site's text right covers them) are read
  word by word. A word is cut out where its text attributes change (`Text.GetAttributeRun`) and
  dropped when they hide it: `invisible`, a font under 5 points, or a colour within a contrast of
  1.5 of its ground. Then it is kept only where a picture of the screen shows ink that looks like
  letters across its own box (every slice of it): at a contrast of at least 2 with the ground,
  inside the window and the page, at least 4 points tall, and under no other window nor Plutos's
  own surface.
- **The picture is the compositor's masked copy only** (ADR-0036): every app but the browser
  black, taken only when some site has its text right and the browser's app is proven and may be
  seen with its text, cut to the page and wiped when the read lets it go. Where the compositor
  can't mask a copy (a 10-bit screen, the magnifier on, a helper that isn't the consumer), no
  picture is taken and no page words are read at all. The mask blacks every place where an
  allowed window isn't opaque, so the browser must say which of its parts are: Plutos's Firefox
  policies turn on `widget.wayland.opaque-region.enabled`. A Firefox without it (a person's
  own profile can turn it off) shows black there, and its page words aren't read.
- **Ink there is taken for the word.** A transparent word laid exactly over visible text (or over a
  picture of text) of its own length is read. A ground that isn't one colour (a photo, a gradient)
  usually drops the words on it; one that mimics strokes may not. Nothing reads the letters
  themselves (no OCR).
- **Words straight in a plain box are not read.** Text directly inside a `div` or `section`, a
  page's body or a custom element is left out: there the bridge can't tell a part the page marked
  `data-pap-secure` or `data-pap-omit` from any other, since Firefox's tree doesn't carry those
  marks. Text in a paragraph, label, heading, list item or cell that is marked that way is read.
- **Names.** A button's, link's, menu item's or tab's name that isn't the words it shows is marked
  `the screen shows: …`; a control or picture that shows no words and whose name isn't on the page
  is marked `not shown on screen`. Any other part's name the page doesn't show is dropped. No
  description is sent: the bridge can't tell which words on the page describe a part.
- **Secret fields are found by Firefox's words** for them: role, states, `text-input-type`,
  autocomplete, name, description, placeholder, id, the parent's words and the words just before
  the field, with the add-on's lists (`core/pap-tree/src/secret_words.rs`). A field secure once
  stays secure for the session, by its object, its id and its name. A field named after a password
  field's text (`aria-labelledby` pointing at it) is cleaned only in the read that got that text.
- **A long part** is read up to 16 pieces between its children and 256 words.
- **Same-site frames** are read as the page, through the bridge only.
