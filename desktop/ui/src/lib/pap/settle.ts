// Busy and idle (Task 29): a page tells the agent when it is busy, so the
// helper waits for it to be done instead of looking again and again. A page
// is busy while any of these is true:
// - the document is still loading (`document.readyState` isn't "complete");
// - a call to the host is in flight (`appCall`, `hostCall`; the page's own
//   PAP calls never count, or its frames going out would keep it busy);
// - the page said so (`Provider.settle(true)`, around a save or an export;
//   each true needs its false);
// - the provider's root has `aria-busy="true"`.
// Busy is sent when the first of them starts, idle after the last ends, and
// nothing in between. While nobody observes the page nothing is watched
// (only the counts are kept), and observing again says busy if it is.

type Listener = () => void;

let calls = 0;
const callListeners = new Set<Listener>();

/** Counts `p`, a call to the host, as in flight until it settles. */
export function trackCall<T>(name: string, p: () => Promise<T>): Promise<T> {
  if (name.startsWith("pap_")) return p();
  calls++;
  for (const l of [...callListeners]) l();
  let promise: Promise<T>;
  try {
    promise = p();
  } catch (e) {
    promise = Promise.reject(e as Error);
  }
  return promise.finally(() => {
    calls--;
    for (const l of [...callListeners]) l();
  });
}

/** The calls to the host in flight now. */
export function callsInFlight(): number {
  return calls;
}

/** One provider's busy state, from all its sources. */
export class Settle {
  private explicit = 0;
  private watching = false;
  private sent = false;
  private mo: MutationObserver | null = null;

  /** `send(busy)` tells the host; it is called only while watching. */
  constructor(
    private readonly root: Element,
    private readonly send: (busy: boolean) => void,
  ) {}

  /** The page says it is busy (a save, an export) or done with it. */
  say(busy: boolean): void {
    if (busy) this.explicit++;
    else if (this.explicit > 0) this.explicit--;
    else return;
    this.update();
  }

  /** Observed: watch the sources and say busy if it is. Not: watch nothing. */
  watch(on: boolean): void {
    if (on === this.watching) return;
    this.watching = on;
    if (on) {
      callListeners.add(this.update);
      document.addEventListener("readystatechange", this.update);
      this.mo = new MutationObserver(this.update);
      this.mo.observe(this.root, { attributes: true, attributeFilter: ["aria-busy"] });
      this.sent = false;
      this.update();
    } else {
      callListeners.delete(this.update);
      document.removeEventListener("readystatechange", this.update);
      this.mo?.disconnect();
      this.mo = null;
      this.sent = false;
    }
  }

  private busy(): boolean {
    return (
      this.explicit > 0 ||
      calls > 0 ||
      document.readyState !== "complete" ||
      this.root.getAttribute("aria-busy") === "true"
    );
  }

  private readonly update = () => {
    if (!this.watching) return;
    const busy = this.busy();
    if (busy === this.sent) return;
    this.sent = busy;
    this.send(busy);
  };
}
