// Office's tabs, as plain data: which files are open, which tab shows, what
// each tab is called and whether it has unsaved changes. No host calls and no
// DOM here, so every rule is easy to read and to test.
import type { OfficeTemplate } from "../../gen/apps/OfficeTemplate";

/** What a file is. The host decides it from the name; the page only shows it. */
export type Kind = "doc" | "sheet" | "slides";

export const KINDS: readonly Kind[] = ["doc", "sheet", "slides"];

/** The editor page each kind opens, next to Office's own (pikko://app/<page>/). */
export const EDITOR_PAGE: Record<Kind, string> = { doc: "docs", sheet: "sheets", slides: "slides" };

/** Words for people. */
export const KIND_NAME: Record<Kind, string> = { doc: "Document", sheet: "Spreadsheet", slides: "Presentation" };

/** A tab's colour on the white bar: documents blue, sheets grey, slides red
 * (the light roles; a mark beside the file's name, never the only sign). */
export const KIND_COLOUR: Record<Kind, string> = { doc: "var(--brand)", sheet: "var(--quiet)", slides: "var(--needs-you)" };

/** A template Home offers: its name is the host's (a closed list, never a path),
 * and the editor it opens in follows from what it is. */
export type TemplateId = OfficeTemplate;

export interface Template {
  id: TemplateId;
  kind: Kind;
  name: string;
  hint: string;
}

/** "From a template", in the order Home shows them. The files are in the
 * package (apps/office/data/templates); the host opens them, not the page. */
export const TEMPLATES: readonly Template[] = [
  { id: "letter", kind: "doc", name: "Letter", hint: "Ask or thank" },
  { id: "cv", kind: "doc", name: "CV", hint: "Work and skills" },
  { id: "invoice", kind: "sheet", name: "Invoice", hint: "Lines, tax, total" },
  { id: "budget", kind: "sheet", name: "Budget", hint: "Money in and out" },
  { id: "presentation", kind: "slides", name: "Presentation", hint: "Nine slides" },
  { id: "essay", kind: "doc", name: "Essay", hint: "Make a case" },
];

/** The most files open at once. Each editor is a page of its own, and the
 * machines this runs on can be small, so the limit is deliberate. */
export const MAX_OPEN = 12;

export interface Tab {
  /** The tab's number for the host (0 up; never reused while it is open). */
  id: number;
  kind: Kind;
  /** The file's token, or null for a new, unsaved file. */
  token: string | null;
  /** What the editor last called itself, without its app name. */
  title: string;
  dirty: boolean;
  /** Its editor has said so, one way or the other, since this page started: a
   * tab that came back may have unsaved text it hasn't found yet. */
  told: boolean;
  /** The editor's frame has been made (a restored tab waits until it is shown). */
  loaded: boolean;
  /** The template a new file starts from, until the editor has used it. Never
   * kept with the saved tabs: a restored tab recovers its own unsaved text. */
  template: TemplateId | null;
}

export interface State {
  tabs: Tab[];
  /** The tab that shows, or "home". */
  active: number | "home";
  /** The next tab number. */
  next: number;
}

export const initial: State = { tabs: [], active: "home", next: 0 };

const TAB_NUMBERS = 24;

/** What opening a file does: the new state, and the tab it landed on. */
export interface Opened {
  state: State;
  /** The tab now showing, or null when there is no room. */
  tab: Tab | null;
  /** The file was already open: its tab was shown, not made again. */
  existing: boolean;
}

/** Opens a file in a tab (a new, unsaved one when `token` is null), or shows
 * the tab that already has the file. A token is the same for the same file, so
 * the token is the file. */
export function open(state: State, kind: Kind, token: string | null, title: string, template: TemplateId | null = null): Opened {
  if (token !== null) {
    const have = state.tabs.find((t) => t.token === token);
    if (have) return { state: { ...state, active: have.id }, tab: have, existing: true };
  }
  if (state.tabs.length >= MAX_OPEN) return { state, tab: null, existing: false };
  // The next number nobody has, going round (a closed tab's number is not reused at once).
  let id = state.next % TAB_NUMBERS;
  while (state.tabs.some((t) => t.id === id)) id = (id + 1) % TAB_NUMBERS;
  const tab: Tab = { id, kind, token, title, dirty: false, told: false, loaded: true, template: token === null ? template : null };
  return { state: { tabs: [...state.tabs, tab], active: id, next: id + 1 }, tab, existing: false };
}

/** Closes a tab; the one before it shows (or the next, or Home). */
export function close(state: State, id: number): State {
  const at = state.tabs.findIndex((t) => t.id === id);
  if (at < 0) return state;
  const tabs = state.tabs.filter((t) => t.id !== id);
  let active = state.active;
  if (active === id) active = tabs[at - 1]?.id ?? tabs[at]?.id ?? "home";
  return { ...state, tabs, active };
}

export function show(state: State, id: number | "home"): State {
  if (id !== "home" && !state.tabs.some((t) => t.id === id)) return state;
  return {
    ...state,
    active: id,
    tabs: state.tabs.map((t) => (t.id === id && !t.loaded ? { ...t, loaded: true } : t)),
  };
}

/** Ctrl+Tab: Home and the tabs in a ring, `step` (1 or -1) along. */
export function cycle(state: State, step: 1 | -1): State {
  const order: (number | "home")[] = ["home", ...state.tabs.map((t) => t.id)];
  const at = order.indexOf(state.active);
  const to = order[(at + step + order.length) % order.length] ?? "home";
  return show(state, to);
}

export function setTitle(state: State, id: number, title: string, dirty: boolean): State {
  return { ...state, tabs: state.tabs.map((t) => (t.id === id ? { ...t, title, dirty, told: true } : t)) };
}

export function unsavedCount(state: State): number {
  return state.tabs.filter((t) => t.dirty).length;
}

/** What the editors put in the window title: `<name>[ (not saved)] - <Docs|Sheets|Slides>`.
 * The name and the unsaved mark are all the tab needs. A title in some other
 * shape is the name as it is, and unsaved when it says so. */
export function parseTitle(title: string): { name: string; dirty: boolean } {
  const m = /^(.*?)( \(not saved\))?(?: - (?:Docs|Sheets|Slides))?$/s.exec(title);
  const name = (m?.[1] ?? title).trim();
  return { name: name === "" ? "Untitled" : name, dirty: m?.[2] !== undefined || title.includes("(not saved)") };
}

/** The part of the state worth keeping while the window is away (the host
 * kept at most 32 KB): the tabs, in order, and which shows. Never any text. */
export interface Saved {
  tabs: { id: number; kind: Kind; token: string | null; title: string }[];
  active: number | "home";
  next: number;
}

export function toSaved(state: State): string {
  const saved: Saved = {
    tabs: state.tabs.map(({ id, kind, token, title }) => ({ id, kind, token, title })),
    active: state.active,
    next: state.next,
  };
  return JSON.stringify(saved);
}

/** The state back from what was kept; anything not in the exact shape is Home alone. */
export function fromSaved(text: string | null): State {
  if (text === null) return initial;
  try {
    const s = JSON.parse(text) as Partial<Saved>;
    if (!Array.isArray(s.tabs) || typeof s.next !== "number") return initial;
    const tabs: Tab[] = [];
    for (const t of s.tabs.slice(0, MAX_OPEN)) {
      if (
        typeof t?.id !== "number" ||
        t.id < 0 ||
        t.id >= TAB_NUMBERS ||
        !KINDS.includes(t.kind) ||
        (t.token !== null && typeof t.token !== "string") ||
        typeof t.title !== "string" ||
        tabs.some((x) => x.id === t.id)
      ) {
        continue;
      }
      // A restored tab shows its last title, and has no frame until it is shown;
      // the editor then recovers its own unsaved text.
      tabs.push({ id: t.id, kind: t.kind, token: t.token, title: t.title.slice(0, 120), dirty: false, told: false, loaded: false, template: null });
    }
    const active = tabs.some((t) => t.id === s.active) ? (s.active as number) : "home";
    const next = Math.max(0, Math.min(TAB_NUMBERS - 1, Math.trunc(s.next)));
    return show({ tabs, active, next }, active);
  } catch {
    return initial;
  }
}

/** The best kind for what a person typed into "Make a …". Words only: the
 * assistant is not asked to decide, and a wrong guess costs one click. */
export function guessKind(text: string): Kind {
  const t = text.toLowerCase();
  if (/\b(spreadsheets?|sheets?|tables?|budgets?|price ?lists?|trackers?|timetables?|invoices?|expenses?|marks?|grades?)\b/.test(t)) return "sheet";
  if (/\b(slides?|presentations?|decks?|pitch|powerpoint)\b/.test(t)) return "slides";
  return "doc";
}
