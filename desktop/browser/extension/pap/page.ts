// The add-on's script in a web page (Task 44d): the page as a PAP tree.
//
// The background puts it into the front tab of a window, and only while the
// helper reads that tab's site (background.ts). It runs in the add-on's own
// world, apart from the page's scripts, and builds the tree from the page with
// pap-web's rules for a page that isn't ours (`outside: true`, outside.ts):
// what a person can see, nothing secret, every control with its shape.
//
// It talks only to the background, over one port, and says nothing about
// where it is: the background takes the site, the address and the tab from
// Firefox. The page is never told: nothing is written into it, no event is
// sent to it, and nothing of this script is reachable from its scripts.
// The one thing the page sees is an action the helper asks for (a press is
// an untrusted click, as Firefox marks every click a script makes).
//
// From the background: `observe` (start reading), `snapshot`, `invoke`,
// `measure` (say the device pixel ratio again) and `stop`. To it: `scale`,
// `frame` and `result`. When the port closes, or on `stop`, it stops for
// good; a later injection into the same page starts a new one.
import { startProvider, type Provider } from "../../../ui/src/lib/pap/observe";
import type { InvokeExpect } from "../../../ui/src/lib/pap/outside";
import type { PapPageInvoke, PapPageResult } from "../../../ui/src/lib/pap/types";
import type { Browser, Port } from "./webext";

declare const browser: Browser;

/** What this script keeps in the add-on's world of the page (never in the
 * page's): whether a provider runs here now. */
interface Here {
  live: boolean;
  port: Port;
  stop(): void;
}

const world = globalThis as unknown as { plutosPap?: Here; plutosPapFor?: unknown };

function start() {
  // The site the background put this in for (expectSite, just before). The
  // tab may hold another document by now: in one of another site, or with no
  // site said, nothing at all happens here, no port, no listener, no read.
  const expected = world.plutosPapFor;
  delete world.plutosPapFor;
  if (typeof expected !== "string" || expected !== location.origin) return;
  // Put in again while it runs: nothing to do. (It goes into the top
  // document only; frames are read as boxes, outside.ts.)
  if (world.plutosPap?.live) return;
  const port = browser.runtime.connect({ name: "pap" });
  let provider: Provider | null = null;
  let media: MediaQueryList | null = null;
  const here: Here = { live: true, port, stop };
  world.plutosPap = here;

  function stop() {
    if (!here.live) return;
    here.live = false;
    media?.removeEventListener("change", scale);
    media = null;
    provider?.stop();
    provider = null;
    try {
      port.disconnect();
    } catch {
      // Already closed.
    }
  }

  /** The device pixel ratio (the page's zoom times the screen's scale), now
   * and whenever it changes. */
  function scale() {
    media?.removeEventListener("change", scale);
    const dpr = window.devicePixelRatio;
    media = window.matchMedia(`(resolution: ${dpr}dppx)`);
    media.addEventListener("change", scale);
    send({ type: "scale", dpr });
  }

  function send(msg: unknown) {
    if (!here.live) return;
    try {
      port.postMessage(msg);
    } catch {
      stop();
    }
  }

  function answer(inv: PapPageInvoke, status: "refused" | "failed", message: string): PapPageResult {
    return { requestId: inv.requestId, status, resultSeq: 0, message };
  }

  port.onDisconnect.addListener(() => stop());
  port.onMessage.addListener((raw) => {
    if (!here.live || !raw || typeof raw !== "object") return;
    const m = raw as { type?: unknown; invoke?: PapPageInvoke; expect?: InvokeExpect };
    switch (m.type) {
      case "observe":
        provider ??= startProvider({
          // A frame the port can't take throws: the provider then starts
          // again from a snapshot.
          send: (frame) => port.postMessage({ type: "frame", frame }),
          root: document.body ?? document.documentElement,
          outside: true,
        });
        provider.observed(true);
        break;
      case "snapshot":
        provider?.snapshot();
        break;
      case "measure":
        scale();
        break;
      case "invoke": {
        const inv = m.invoke;
        if (!inv || typeof inv !== "object") return;
        const run = provider
          ? provider.invoke(inv, m.expect)
          : Promise.resolve(answer(inv, "refused", "The page isn't read."));
        run.then(
          (result) => send({ type: "result", result }),
          () => send({ type: "result", result: answer(inv, "failed", "The action failed.") }),
        );
        break;
      }
      case "stop":
        stop();
        break;
    }
  });
  scale();
}

start();
