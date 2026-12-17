// What every app page shares for PAP: starting the page's provider on its
// bridge (an Office editor in a tab reaches the host through the Office page,
// which tags its calls with the tab), the results a verb gives, and the undo
// tokens a page hands out.
//
// An undo token names one change this page made for the agent. It is used
// once, and only while the page lives: a page that starts again has none,
// and `<namespace>.undo` then refuses (Plutos falls back to the file
// snapshot). Each editor checks, before it takes a change back, that what the
// change did is still there, so an undo never overwrites what the student
// did since.
import { startAppProvider } from "../../lib/appbridge";
import type { Provider } from "../../lib/pap/observe";
import type { VerbResult } from "../../lib/pap/verbs";

let provider: Provider | null = null;

/** Starts this page's provider once; `documents` lists the file tokens of
 * what the page has open (Office's own page has none of its own; Files names
 * the folder it shows). */
export function startPap(documents?: () => string[]): Provider {
  provider ??= startAppProvider(documents ? { documents } : {});
  return provider;
}

/** The open documents changed: the host gets them with a fresh snapshot. */
export function documentsChanged(): void {
  provider?.snapshot();
}

export const done = (undoToken?: string): VerbResult => (undoToken === undefined ? { status: "done" } : { status: "done", undoToken });
export const refused = (message: string): VerbResult => ({ status: "refused", message });
export const failed = (message: string): VerbResult => ({ status: "failed", message });

/** A verb's refusal while the file shown is about to go. */
export const OPENING = "Another file is being opened here. Try again once it is.";

/** Changes kept for undo, newest last, at most this many. */
const MAX_TOKENS = 64;

/** One page's undo tokens: `issue` keeps a change, `take` hands it back once. */
export class UndoTokens<T> {
  private readonly kept = new Map<string, T>();
  private next = 1;
  /** Different for each page, so a token from an earlier page never names a
   * change of this one. */
  private readonly page = Math.floor(Math.random() * 0xffffffff)
    .toString(36)
    .padStart(7, "0");

  constructor(private readonly prefix: string) {}

  issue(change: T): string {
    const token = `${this.prefix}-${this.page}-${this.next++}`;
    this.kept.set(token, change);
    while (this.kept.size > MAX_TOKENS) this.kept.delete(this.kept.keys().next().value as string);
    return token;
  }

  take(token: string): T | undefined {
    const c = this.kept.get(token);
    this.kept.delete(token);
    return c;
  }

  /** Puts a change back when its undo could not run (it may be tried again). */
  keep(token: string, change: T): void {
    this.kept.set(token, change);
  }

  values(): IterableIterator<T> {
    return this.kept.values();
  }

  clear(): void {
    this.kept.clear();
  }
}
