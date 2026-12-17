// What every app page shares for PAP: starting the page's provider on its
// bridge (an Office editor in a tab reaches the host through the Office page,
// which tags its calls with the tab), the results a verb gives, and the undo
// tokens a page hands out.
//
// An undo token names one change this page made for the agent. It is used
// once, and only while the page lives: a page that starts again has none,
// and `<namespace>.undo` then refuses (Plutos falls back to the file
// snapshot). Nothing else says whose change it is: Plutos may offer a token to
// another tab or window, whose own page must refuse it and change nothing. So
// a token holds 128 random bits, made again for each document shown. Each
// editor checks, before it takes a change back, that what the change did is
// still there, so an undo never overwrites what the student did since.
import { useEffect } from "preact/hooks";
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

/** The page's own busy state (a save, an export, a file operation under
 * way) told to the agent as busy, then idle once it ends (Task 29). Calls to
 * the host in flight count by themselves; this covers the work between them. */
export function useSettle(busy: boolean): void {
  useEffect(() => {
    if (!busy) return;
    const p = provider;
    p?.settle(true);
    return () => p?.settle(false);
  }, [busy]);
}

/** The open documents changed: the host gets them with a fresh snapshot. */
export function documentsChanged(): void {
  provider?.snapshot();
}

export const done = (undoToken?: string): VerbResult => (undoToken === undefined ? { status: "done" } : { status: "done", undoToken });
export const refused = (message: string): VerbResult => ({ status: "refused", message });
export const failed = (message: string): VerbResult => ({ status: "failed", message });

const ANOTHER_SHOWN = "Another file is open here now, so I left it as it is.";
/** A verb's refusal while the file shown is about to go. */
export const OPENING = "Another file is being opened here. Try again once it is.";
/** How long a verb waits for a load to end (a look at the file that changes
 * nothing is over in a moment). It must stay well below the time the helper
 * gives an app to answer (`[pap] invoke_timeout_ms`, 2000 unless set): a
 * refusal after that is never heard, and Plutos says the change may or may not
 * have happened when it didn't. */
const LOAD_WAIT_MS = 1200;

/** The loads under way in a page whose host opens a file before the page shows
 * it: meanwhile the page still shows the last one, which is about to go. */
export class Loads {
  private now: Promise<void> | null = null;

  /** `shown` names what the page shows: it changes with each file shown, and
   * is 0 until the first. */
  constructor(private readonly shown: () => number) {}

  /** Runs `load`, which ends once the page shows what the host opened. */
  run<T>(load: () => Promise<T>): Promise<T> {
    const going = load();
    const all: Promise<void> = Promise.allSettled([this.now, going]).then(() => {
      if (this.now === all) this.now = null;
    });
    this.now = all;
    return going;
  }

  /** Runs a verb meant for the file shown now: never while another is loaded
   * or once another is shown. */
  async verb(run: () => VerbResult | Promise<VerbResult>): Promise<VerbResult> {
    const was = this.shown();
    if (this.now !== null) {
      let over = false;
      const timer = new Promise<void>((ok) => setTimeout(() => ((over = true), ok()), LOAD_WAIT_MS));
      while (this.now !== null && !over) await Promise.race([this.now, timer]);
      if (this.now !== null) return refused(OPENING);
    }
    return was === 0 || this.shown() === was ? run() : refused(ANOTHER_SHOWN);
  }
}

/** Changes kept for undo, newest last, at most this many. */
const MAX_TOKENS = 64;

/** One page's undo tokens: `issue` keeps a change, `take` hands it back once. */
export class UndoTokens<T> {
  private readonly kept = new Map<string, T>();
  private next = 1;
  /** Different for each page and each document it shows, so a token from
   * another one never names a change of this one. */
  private shown = randomName();

  constructor(private readonly prefix: string) {}

  /** Names the document shown now: another one after `clear`. */
  mark(): string {
    return this.shown;
  }

  /** The token of `change`; none if it was made in the document `mark`
   * names and another is shown by now. */
  issue(change: T, mark = this.shown): string | undefined {
    if (mark !== this.shown) return undefined;
    const token = `${this.prefix}-${this.shown}-${this.next++}`;
    this.kept.set(token, change);
    while (this.kept.size > MAX_TOKENS) this.kept.delete(this.kept.keys().next().value as string);
    return token;
  }

  take(token: string): T | undefined {
    const c = this.kept.get(token);
    this.kept.delete(token);
    return c;
  }

  /** Puts a change back when its undo could not run (it may be tried again),
   * unless another document is shown by now. */
  keep(token: string, change: T): void {
    if (token.startsWith(`${this.prefix}-${this.shown}-`)) this.kept.set(token, change);
  }

  values(): IterableIterator<T> {
    return this.kept.values();
  }

  /** Another document is shown: no change made before can be taken back. */
  clear(): void {
    this.kept.clear();
    this.shown = randomName();
  }
}

/** 128 random bits, in hex. */
function randomName(): string {
  return [...crypto.getRandomValues(new Uint8Array(16))].map((b) => b.toString(16).padStart(2, "0")).join("");
}
