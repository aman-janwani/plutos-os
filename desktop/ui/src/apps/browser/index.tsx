// Plutos Browser's chrome. Stub of Task 45b's page (one tab: the address, the star and the menu
// button), so Task 45d's find bar and permission bar have a home on this branch; 45b's Chrome,
// AddressBar and Refused replace it. The host sends `browser_state`; the page sends
// `browser_*` calls and never touches a web page.
import { useEffect, useState } from "preact/hooks";
import type { BrowserState } from "../../gen/apps/BrowserState";
import { appCall, onHostEvent } from "../../lib/appbridge";
import { startApp } from "../_shell";
import { bookmark } from "./Bookmarks";
import { FindBar } from "./FindBar";
import { menu } from "./Menu";
import { PermissionBar } from "./PermissionBar";
import "./browser.css";

function Chrome() {
  const [state, setState] = useState<BrowserState | null>(null);
  const [typed, setTyped] = useState<string | null>(null);

  useEffect(() => {
    const off = onHostEvent((e) => {
      const ev = e as { event?: string; data?: BrowserState };
      if (ev.event === "browser_state" && ev.data) setState(ev.data);
    });
    appCall({ call: "browser_ready" }).then(
      (s) => setState((now) => now ?? (s as BrowserState)),
      () => undefined,
    );
    return off;
  }, []);

  const tab = state?.tabs.find((t) => t.id === state.front);
  const tools = state?.tools;
  const go = (e: Event) => {
    e.preventDefault();
    if (typed) appCall({ call: "browser_navigate", args: { input: typed } }).catch(() => undefined);
    setTyped(null);
  };

  return (
    <div class="bc">
      <form class="bc-row" onSubmit={go}>
        <input
          class="bc-address"
          aria-label="Address"
          dir="ltr"
          value={typed ?? tab?.url ?? ""}
          onInput={(e) => setTyped(e.currentTarget.value)}
        />
        <button
          type="button"
          class="bt-key"
          aria-pressed={tools?.bookmarked ?? false}
          aria-label={tools?.bookmarked ? "Remove bookmark" : "Bookmark this page"}
          onClick={() => bookmark({ kind: "toggle" })}
        >
          {tools?.bookmarked ? "★" : "☆"}
        </button>
        <button
          type="button"
          class="bt-key"
          aria-label="Menu"
          aria-haspopup="menu"
          aria-expanded={tools?.popover === "menu"}
          onClick={() => menu(tools?.popover ? "close" : "show")}
        >
          ⋯
        </button>
      </form>
      {tools?.find ? <FindBar find={tools.find} /> : null}
      {tools?.ask ? <PermissionBar ask={tools.ask} /> : null}
    </div>
  );
}

startApp(() => <Chrome />);
