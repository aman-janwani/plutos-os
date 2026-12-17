// Plutos Browser's chrome: the browser's own buttons, a Plutos web app. The
// page itself is never here: it is a native WebKit view the browser places
// over the page area this page reports. The page's title and address arrive
// in `browser_state` and are shown as text only.
import { useEffect, useState } from "preact/hooks";
import { appCall, onHostEvent } from "../../lib/appbridge";
import type { BrowserState } from "../../gen/apps/BrowserState";
import { startApp } from "../_shell";
import { Chrome } from "./Chrome";
import "./browser.css";

/** What the host sends, read defensively: anything else is ignored. */
function asState(v: unknown): BrowserState | null {
  const s = v as BrowserState | null;
  return s && Array.isArray(s.tabs) && typeof s.front === "number" && typeof s.refused === "boolean" ? s : null;
}

function Browser() {
  const [state, setState] = useState<BrowserState | null>(null);
  const [focusAsk, setFocusAsk] = useState(0);

  useEffect(() => {
    const stop = onHostEvent((e) => {
      const ev = e as { event?: string; data?: unknown };
      if (ev.event === "browser_state") {
        const s = asState(ev.data);
        if (s) setState(s);
      } else if (ev.event === "browser_focus_address") {
        setFocusAsk((n) => n + 1);
      }
    });
    appCall({ call: "browser_ready" }).then(
      (r) => {
        const s = asState(r);
        if (s) setState((now) => now ?? s);
      },
      () => setState((now) => now ?? { tabs: [], front: 0, refused: true }),
    );
    return stop;
  }, []);

  return state ? <Chrome state={state} focusAsk={focusAsk} /> : null;
}

startApp(() => <Browser />);
