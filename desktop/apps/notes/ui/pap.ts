// Notes' app verbs for the agent, the parts that need no page: what setting
// a title and adding text do to a note's text, and what taking each back
// does. A note's title is its first non-blank line (titleOf), so setting it
// changes the start of the text and adding changes the end; each change is
// kept as the text it put there, and is taken back only while that text is
// still where it was put, so an undo never eats what the student wrote since.

/** What `notes.undo` takes back; every kind names its note by id. */
export type Change =
  /** `notes.new` made this note. */
  | { kind: "new"; id: string }
  /** `notes.delete` put this note in the trash. */
  | { kind: "delete"; id: string }
  /** The note began with `was`, and `notes.set_title` made it begin with `now`. */
  | { kind: "head"; id: string; was: string; now: string }
  /** `notes.append` put `added` at the end of the note. */
  | { kind: "tail"; id: string; added: string };

/** A title is at most this many characters (the list shows no more). */
export const MAX_TITLE = 80;

/** A checklist line ("- [ ] milk"): never a title to overwrite. */
const ITEM = /^\s*- \[( |x|X)\] /;

/** Why `title` can't be a note's title, or null when it can. */
export function titleProblem(title: string): string | null {
  const t = title.trim();
  if (t === "") return "A title needs some words.";
  if (/[\r\n]/.test(t)) return "A title is one line.";
  if ([...t].length > MAX_TITLE) return `A title is at most ${MAX_TITLE} characters.`;
  return null;
}

/**
 * The start of `body` that setting its title to `title` replaces (`was`) and
 * what replaces it (`now`): the first non-blank line, when it is a title (a
 * short line, not a checklist item); otherwise nothing, and `title` goes on a
 * line of its own above the text, so no writing is lost.
 */
export function retitle(body: string, title: string): { was: string; now: string } {
  const lines = body.split("\n");
  const at = lines.findIndex((l) => l.trim() !== "");
  const line = at < 0 ? undefined : lines[at];
  if (line !== undefined && [...line.trim()].length <= MAX_TITLE && !ITEM.test(line)) {
    const head = lines.slice(0, at);
    return { was: [...head, line].join("\n"), now: [...head, title].join("\n") };
  }
  return { was: "", now: body === "" ? title : `${title}\n` };
}

/** What adding `text` to the end of `body` puts there: on a new line, unless
 * the note is empty or already ends with one. */
export function appendTo(body: string, text: string): string {
  return body === "" || body.endsWith("\n") ? text : `\n${text}`;
}

/** `body` with change `c` taken back, or null when what it put there isn't
 * there any more (the student changed it since). */
export function takeBack(c: Change, body: string): string | null {
  if (c.kind === "head") {
    if (!body.startsWith(c.now)) return null;
    // The title line is whole: not the start of a longer line the student made.
    if (!c.now.endsWith("\n") && body.length > c.now.length && body[c.now.length] !== "\n") return null;
    return c.was + body.slice(c.now.length);
  }
  if (c.kind === "tail") {
    const at = body.length - c.added.length;
    if (at < 0 || !body.endsWith(c.added)) return null;
    // Added on a line of its own, or at the start of a line: the line is whole.
    if (!c.added.startsWith("\n") && at > 0 && body[at - 1] !== "\n") return null;
    return body.slice(0, at);
  }
  return null;
}
