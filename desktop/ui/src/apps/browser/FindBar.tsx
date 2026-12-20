// Find in page (Task 45d): a bar in the chrome. WebKit finds and highlights the matches in the
// tab; the bar sends the text and shows how many there are.
import { useEffect, useRef, useState } from "preact/hooks";
import type { FindView } from "../../gen/apps/FindView";
import { appCall } from "../../lib/appbridge";
import "./tools.css";

const find = (text: string, backwards: boolean) =>
  appCall({ call: "browser_find", args: { text, backwards } }).catch(() => undefined);

function count(f: FindView): string {
  if (!f.text) return "";
  if (!f.found || f.count === 0) return "Not on this page";
  return f.count === 1 ? "1 match" : `${f.count.toLocaleString()} matches`;
}

export function FindBar({ find: f }: { find: FindView }) {
  const input = useRef<HTMLInputElement>(null);
  const [text, setText] = useState(f.text);

  useEffect(() => {
    input.current?.focus();
  }, []);

  const onKeyDown = (e: KeyboardEvent) => {
    if (e.key === "Enter") {
      e.preventDefault();
      if (text) find(text, e.shiftKey);
    } else if (e.key === "Escape") {
      e.preventDefault();
      find("", false);
    }
  };

  return (
    <div class="bt-bar bt-find" role="search" aria-label="Find in page">
      <input
        ref={input}
        class="bt-input"
        type="search"
        aria-label="Find in page"
        placeholder="Find in page"
        value={text}
        maxLength={500}
        onInput={(e) => {
          const t = e.currentTarget.value;
          setText(t);
          find(t, false);
        }}
        onKeyDown={onKeyDown}
      />
      <span class="bt-count" role="status">
        {count(f)}
      </span>
      <button type="button" class="bt-key" aria-label="Previous match" disabled={!text} onClick={() => find(text, true)}>
        ↑
      </button>
      <button type="button" class="bt-key" aria-label="Next match" disabled={!text} onClick={() => find(text, false)}>
        ↓
      </button>
      <button type="button" class="bt-key" onClick={() => find("", false)}>
        Done
      </button>
    </div>
  );
}
