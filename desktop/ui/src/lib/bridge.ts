// The page's side of the bridge. Calls go to the host as JSON strings through
// the one `pikko` message handler and come back as a Reply. Events arrive
// through window.__pikko.onEvent(e), called by the host with `e` as data: the
// event's JSON text (WebKit's call-function arguments can't carry booleans,
// arrays or null), parsed here, never evaluated.
import type { Call } from "../gen/Call";
import type { Envelope } from "../gen/Envelope";
import type { Event } from "../gen/Event";
import type { Reply } from "../gen/Reply";
import { startProtectReporter } from "./protect";
import { applyA11y } from "./a11y";
import { startProvider, type Provider } from "./pap/observe";
import { MAX_PART_BYTES, type PapPageFrame } from "./pap/types";

interface PikkoHandler {
  postMessage(message: string): Promise<unknown>;
}

declare global {
  interface Window {
    webkit?: { messageHandlers?: { pikko?: PikkoHandler } };
    __pikko?: { onEvent(e: string): void };
  }
}

type EventName = Event["event"];
/** An event's data; `undefined` for an event that carries none. */
type EventData<K extends EventName> = Extract<Event, { event: K }> extends { data: infer D } ? D : undefined;

let nextId = 1;
const listeners = new Map<EventName, Set<(data: never) => void>>();

/** Asks the host; resolves with the reply's `ok`, rejects with its `err`. */
export async function call<C extends Call>(c: C): Promise<unknown> {
  const handler = window.webkit?.messageHandlers?.pikko;
  if (!handler) {
    throw new Error("Not running inside Plutos's shell.");
  }
  const envelope: Envelope = { id: nextId, body: c };
  nextId = nextId >= 0xffffffff ? 1 : nextId + 1;
  const reply = (await handler.postMessage(JSON.stringify(envelope))) as Reply;
  if (reply.err !== null && reply.err !== undefined) {
    throw new Error(reply.err);
  }
  if (c.call === "surface_ready") {
    // The surface is on screen: from here it says where its protected
    // elements are (the surface is named by the folder the page lives in).
    startProtectReporter(location.pathname.split("/").find((p) => p !== "") ?? "page");
  }
  return reply.ok;
}

/** Calls `cb` with each event's data; returns a function that stops it. */
export function on<K extends EventName>(event: K, cb: (data: EventData<K>) => void): () => void {
  let set = listeners.get(event);
  if (!set) {
    set = new Set();
    listeners.set(event, set);
  }
  const fn = cb as (data: never) => void;
  set.add(fn);
  return () => {
    set.delete(fn);
  };
}

window.__pikko = {
  onEvent(text: string) {
    let e: Event;
    try {
      e = JSON.parse(text) as Event;
    } catch {
      return;
    }
    for (const cb of listeners.get(e.event) ?? []) {
      (cb as (data: unknown) => void)((e as { data?: unknown }).data);
    }
  },
};

// Every surface follows the desktop's accessibility settings (Task 31).
on("a11y", applyA11y);

/** The shell surfaces whose pages publish a PAP tree, by the folder each
 * page lives in. No other surface ever starts a provider: the cc bar,
 * banners, dialogs, cards, the lock screen, the greeter and first-run never
 * do, and the host and the bridge refuse their PAP calls too. */
const SHELL_TREES = { dock: "dock", menubar: "menubar", appgrid: "appsgrid", home: "home" } as const;
export type ShellTree = keyof typeof SHELL_TREES;

/** Most a shell page's frame part may be, as JSON: the shell bridge's
 * message cap (64 KiB) less room for the call around it. */
const SHELL_PART_BYTES = MAX_PART_BYTES - 1024;
/** How many times in a row a refused tree is started over before giving up
 * until the host says it observes again. */
const MAX_SHELL_RESYNCS = 3;

/** `f` as a shell page sends it: see-only. No node offers an action, no verb
 * is described and no document is open, whatever the page holds (the host
 * and the helper drop them again). */
function seeOnly(f: PapPageFrame): PapPageFrame {
  if (f.kind !== "snapshot" && f.kind !== "diff") return f;
  const nodes = (f.kind === "snapshot" ? f.nodes : f.upserts).map((n) => {
    const { actions: _, ...rest } = n;
    return rest;
  });
  if (f.kind === "snapshot") {
    const { actions: _a, documents: _d, ...rest } = f;
    return { ...rest, nodes };
  }
  const { actions: _a, ...rest } = f;
  return { ...rest, upserts: nodes };
}

/** Publishes what the shell surface `surface` shows as a see-only PAP tree
 * for the assistant to read (Task 15). It never acts: the page registers no
 * verb and never runs an invoke (the host answers each one refused). Only
 * the dock, the menu bar, the app grid and the home call this; a page in any
 * other surface's folder gets nothing. Returns undefined there. */
export function startShellProvider(surface: ShellTree): Provider | undefined {
  const folder = location.pathname.split("/").find((p) => p !== "");
  if (!Object.hasOwn(SHELL_TREES, surface) || folder !== SHELL_TREES[surface]) {
    console.error(`pap: ${String(folder)} publishes no tree`);
    return undefined;
  }
  // Hover text never enters a shell tree (window titles, app ids).
  document.body.setAttribute("data-pap-no-title", "");
  let observed = false;
  /** Bumped with every `pap_open`: replies to older frames are stale. */
  let epoch = 0;
  let resyncs = 0;

  const open = () => {
    epoch++;
    return call({ call: "pap_open" });
  };
  const send = (frame: PapPageFrame) => {
    const sentIn = epoch;
    call({ call: "pap_frame", args: { frame: seeOnly(frame) } }).then(
      () => {
        const whole = frame.kind !== "snapshot" || !frame.more;
        if (sentIn === epoch && whole) resyncs = 0;
      },
      (e: unknown) => {
        if (sentIn === epoch) refused(e);
      },
    );
  };
  const provider = startProvider({ send, maxPartBytes: SHELL_PART_BYTES });

  const setObserved = (want: boolean) => {
    observed = want;
    if (want) resyncs = 0;
    provider.observed(want);
  };
  const refused = (e: unknown) => {
    if (resyncs >= MAX_SHELL_RESYNCS) {
      epoch++;
      console.error("pap: the shell keeps refusing this surface's tree", e);
      observed = false;
      provider.observed(false);
      return;
    }
    resyncs++;
    void open().catch(() => undefined);
    if (observed) provider.snapshot();
  };

  const stops = [
    on("pap_observed", (d) => {
      if (d.on && !observed) void open().catch(() => undefined);
      setObserved(d.on);
    }),
    on("pap_resync", () => {
      // The host lost a change: start over.
      void open().catch(() => undefined);
      if (observed) provider.snapshot();
    }),
  ];

  open().then(
    (r) => setObserved((r as { on?: unknown } | null)?.on === true),
    () => undefined,
  );

  return {
    observed: setObserved,
    snapshot: () => provider.snapshot(),
    settle: (busy) => provider.settle(busy),
    // A shell tree is see-only: nothing on it is ever run.
    invoke: (inv) =>
      Promise.resolve({
        requestId: inv.requestId,
        status: "refused",
        resultSeq: 0,
        message: "That belongs to Plutos, so I didn't touch it.",
      }),
    stop() {
      for (const stop of stops) stop();
      provider.stop();
    },
  };
}
