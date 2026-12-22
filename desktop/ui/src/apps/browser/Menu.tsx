// The browser menu (Task 45d; Task 45e's "New private window", Task 45j's "Open in Firefox" and
// "About Plutos Browser", which credits the tracker list, ADR-0037). It is drawn in the popover, a small chrome view over the page,
// never in the page. Each item is one call to the host; the host does the work.
import { useEffect, useRef } from "preact/hooks";
import type { BrowserTools } from "../../gen/apps/BrowserTools";
import type { MenuItem } from "../../gen/apps/MenuItem";
import { appCall } from "../../lib/appbridge";
import { OPEN_IN_FIREFOX } from "./CompatBar";
import "./tools.css";

export const menu = (item: MenuItem) =>
  appCall({ call: "browser_menu", args: { item } }).catch(() => undefined);

const percent = (zoom: number) => `${Math.round(zoom * 100)}%`;

/** `webApp`: the name of the ready-made web app this window is, whose menu has
 * no private window and no bookmarks. */
export function Menu({ tools, webApp }: { tools: BrowserTools; webApp?: string | undefined }) {
  const list = useRef<HTMLDivElement>(null);

  useEffect(() => {
    list.current?.querySelector<HTMLButtonElement>("[role^=menuitem]")?.focus();
  }, []);

  // Up and Down move between the items, and wrap; Home and End jump.
  const onKeyDown = (e: KeyboardEvent) => {
    const items = [...(list.current?.querySelectorAll<HTMLButtonElement>("[role^=menuitem]") ?? [])];
    const at = items.indexOf(document.activeElement as HTMLButtonElement);
    const to =
      e.key === "ArrowDown" ? at + 1 : e.key === "ArrowUp" ? at - 1 : e.key === "Home" ? 0 : e.key === "End" ? -1 : null;
    if (to === null || items.length === 0) return;
    e.preventDefault();
    items[(to + items.length) % items.length]?.focus();
  };

  return (
    <div class="bt-menu" role="menu" aria-label={webApp ? `${webApp} menu` : "Browser menu"} ref={list} onKeyDown={onKeyDown}>
      <button type="button" role="menuitem" class="bt-item" onClick={() => menu("find")}>
        Find in page
      </button>
      <div class="bt-zoom" role="group" aria-label="Zoom">
        <span class="bt-zoom-label">Zoom</span>
        <button type="button" role="menuitem" class="bt-key" aria-label="Zoom out" onClick={() => menu("zoom_out")}>
          −
        </button>
        <button
          type="button"
          role="menuitem"
          class="bt-key bt-zoom-level"
          aria-label={`Zoom ${percent(tools.zoom)}, reset to 100%`}
          onClick={() => menu("zoom_reset")}
        >
          {percent(tools.zoom)}
        </button>
        <button type="button" role="menuitem" class="bt-key" aria-label="Zoom in" onClick={() => menu("zoom_in")}>
          +
        </button>
      </div>
      <button
        type="button"
        role="menuitemcheckbox"
        aria-checked={tools.reader}
        class="bt-item"
        onClick={() => menu("reader")}
      >
        Reader view
      </button>
      <button type="button" role="menuitem" class="bt-item" onClick={() => menu("print")}>
        Print…
      </button>
      <button type="button" role="menuitem" class="bt-item" onClick={() => menu("open_in_firefox")}>
        {OPEN_IN_FIREFOX}
      </button>
      {webApp ? null : (
        <button type="button" role="menuitem" class="bt-item" onClick={() => menu("new_private_window")}>
          New private window
        </button>
      )}
      <hr class="bt-line" />
      <button type="button" role="menuitem" class="bt-item" onClick={() => menu("downloads")}>
        Downloads
      </button>
      {webApp ? null : (
        <button type="button" role="menuitem" class="bt-item" onClick={() => menu("bookmarks")}>
          Bookmarks
        </button>
      )}
      <hr class="bt-line" />
      <button type="button" role="menuitem" class="bt-item" onClick={() => menu("about")}>
        About {webApp ?? "Plutos Browser"}
      </button>
    </div>
  );
}
