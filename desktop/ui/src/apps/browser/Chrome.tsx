// The bar (back, forward, reload or stop, the address) and the page area
// under it. The host keeps the page view over the page area, so this page
// reports where that is, and again whenever it moves or changes size.
import { useEffect, useRef, useState } from "preact/hooks";
import { appCall } from "../../lib/appbridge";
import type { AppCall } from "../../gen/apps/AppCall";
import type { BrowserState } from "../../gen/apps/BrowserState";
import { AddressBar } from "./AddressBar";
import { Refused } from "./Refused";

function send(c: AppCall): void {
  appCall(c).catch((e: unknown) => console.log(`browser: ${c.call} failed: ${e instanceof Error ? e.message : String(e)}`));
}

/** Reports the page area's rectangle to the host while `on`, once per change. */
function usePageArea(on: boolean) {
  const area = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!on) return;
    let placed = "";
    const place = () => {
      const el = area.current;
      if (!el) return;
      const r = el.getBoundingClientRect();
      if (r.width < 1 || r.height < 1) return;
      const rect = { x: Math.round(r.x), y: Math.round(r.y), width: Math.round(r.width), height: Math.round(r.height) };
      const key = JSON.stringify(rect);
      if (key === placed) return;
      placed = key;
      appCall({ call: "browser_page_area", args: { rect } }).catch(() => {
        placed = "";
      });
    };
    place();
    window.addEventListener("resize", place);
    const ro = new ResizeObserver(place);
    ro.observe(document.body);
    if (area.current) ro.observe(area.current);
    return () => {
      window.removeEventListener("resize", place);
      ro.disconnect();
    };
  }, [on]);
  return area;
}

const Icon = ({ d }: { d: string }) => (
  <svg class="br-icon" viewBox="0 0 20 20" aria-hidden="true" focusable="false">
    <path d={d} />
  </svg>
);

const BACK = "M12.5 4.5 7 10l5.5 5.5";
const FORWARD = "M7.5 4.5 13 10l-5.5 5.5";
const RELOAD = "M15.5 10a5.5 5.5 0 1 1-1.6-3.9M15.5 4v3h-3";
const STOP = "M5.5 5.5l9 9M14.5 5.5l-9 9";

export function Chrome({ state, focusAsk }: { state: BrowserState; focusAsk: number }) {
  const refused = state.refused;
  const tab = state.tabs.find((t) => t.id === state.front) ?? null;
  const area = usePageArea(!refused);
  const empty = !tab || tab.url === "";
  const [keyAsk, setKeyAsk] = useState(0);

  // The keys, while the chrome has the keyboard (the window catches them
  // first when the page has it).
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const ctrl = e.ctrlKey && !e.altKey && !e.metaKey;
      const alt = e.altKey && !e.ctrlKey && !e.metaKey;
      const plain = !e.ctrlKey && !e.altKey && !e.metaKey;
      if ((ctrl && e.key.toLowerCase() === "l") || (alt && e.key.toLowerCase() === "d") || (plain && e.key === "F6")) {
        e.preventDefault();
        setKeyAsk((n) => n + 1);
        return;
      }
      if (refused || !tab) return;
      let c: AppCall | null = null;
      if (alt && e.key === "ArrowLeft" && tab.can_back) c = { call: "browser_back" };
      else if (alt && e.key === "ArrowRight" && tab.can_forward) c = { call: "browser_forward" };
      else if ((ctrl && e.key.toLowerCase() === "r") || (plain && e.key === "F5")) c = { call: "browser_reload" };
      if (!c) return;
      e.preventDefault();
      send(c);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [refused, tab]);

  return (
    <div class="browser">
      <div class="br-bar" role="toolbar" aria-label="Browser">
        <button
          type="button"
          class="br-key"
          aria-label="Back"
          title="Back"
          disabled={refused || !tab?.can_back}
          onClick={() => send({ call: "browser_back" })}
        >
          <Icon d={BACK} />
        </button>
        <button
          type="button"
          class="br-key"
          aria-label="Forward"
          title="Forward"
          disabled={refused || !tab?.can_forward}
          onClick={() => send({ call: "browser_forward" })}
        >
          <Icon d={FORWARD} />
        </button>
        {tab?.loading ? (
          <button type="button" class="br-key" aria-label="Stop" title="Stop" onClick={() => send({ call: "browser_stop" })}>
            <Icon d={STOP} />
          </button>
        ) : (
          <button
            type="button"
            class="br-key"
            aria-label="Reload"
            title="Reload"
            disabled={refused || empty}
            onClick={() => send({ call: "browser_reload" })}
          >
            <Icon d={RELOAD} />
          </button>
        )}
        <AddressBar tab={tab} disabled={refused} focusAsk={focusAsk + keyAsk} />
      </div>
      {refused ? (
        <Refused onFirefox={() => appCall({ call: "browser_open_firefox" })} />
      ) : (
        <div class="br-page" ref={area} data-testid="page-area" role="region" aria-label="Page">
          {empty ? <p class="br-hint">Type a web address to open a page.</p> : null}
        </div>
      )}
    </div>
  );
}
