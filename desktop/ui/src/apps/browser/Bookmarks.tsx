// The bookmarks list (Task 45d), in the popover over the page. The star in the address bar adds
// or removes the page; here a bookmark opens in the tab, or goes.
import type { BookmarkItem } from "../../gen/apps/BookmarkItem";
import type { BookmarkOp } from "../../gen/apps/BookmarkOp";
import { appCall } from "../../lib/appbridge";
import "./tools.css";

export const bookmark = (op: BookmarkOp) => appCall({ call: "browser_bookmark", args: { op } }).catch(() => undefined);

export function Bookmarks({ items }: { items: BookmarkItem[] }) {
  return (
    <section class="bt-list" aria-label="Bookmarks">
      <header class="bt-list-head">
        <h1 class="bt-title">Bookmarks</h1>
      </header>
      {items.length === 0 ? (
        <p class="bt-empty">No bookmarks yet. The star in the address bar keeps the page you're on.</p>
      ) : (
        <ul class="bt-rows">
          {items.map((b) => (
            <li key={b.id} class="bt-row">
              <button type="button" class="bt-row-text bt-open" onClick={() => bookmark({ kind: "open", id: b.id })}>
                <span class="bt-name" dir="auto">
                  {b.title}
                </span>
                <span class="bt-sub" dir="ltr">
                  {b.url}
                </span>
              </button>
              <button
                type="button"
                class="bt-key"
                aria-label={`Remove ${b.title}`}
                onClick={() => bookmark({ kind: "remove", id: b.id })}
              >
                Remove
              </button>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
