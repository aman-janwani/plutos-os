// The address bar: shows where the front page is and opens what is typed.
// While the person edits, a new state never overwrites what they type;
// Escape puts the page's own address back. The lock says how safe the
// connection is, in plain words.
import { useEffect, useRef, useState } from "preact/hooks";
import { appCall } from "../../lib/appbridge";
import type { Security } from "../../gen/apps/Security";
import type { TabView } from "../../gen/apps/TabView";

const LOCK = "M6.5 9V7a3.5 3.5 0 0 1 7 0v2M5.5 9h9v7h-9z";
const WARN = "M10 3.5 17 16H3zM10 8.5v3.5M10 14v.01";

const SECURITY: Record<Security, { label: string; text: string | null; d: string }> = {
  secure: { label: "Secure connection", text: null, d: LOCK },
  not_secure: { label: "Not secure", text: "Not secure", d: WARN },
  error: { label: "Not safe: this site's certificate isn't valid", text: "Not safe", d: WARN },
};

function SecurityBadge({ security }: { security: Security }) {
  const s = SECURITY[security];
  return (
    <span class="br-security" data-security={security} data-testid="security" role="img" aria-label={s.label} title={s.label}>
      <svg class="br-icon" viewBox="0 0 20 20" aria-hidden="true" focusable="false">
        <path d={s.d} />
      </svg>
      {s.text ? <span aria-hidden="true">{s.text}</span> : null}
    </span>
  );
}

export function AddressBar({ tab, disabled, focusAsk }: { tab: TabView | null; disabled: boolean; focusAsk: number }) {
  const url = tab?.url ?? "";
  const input = useRef<HTMLInputElement>(null);
  const [text, setText] = useState(url);
  const [editing, setEditing] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);

  // The page's address, unless the person is typing.
  useEffect(() => {
    if (!editing) setText(url);
  }, [url, editing]);

  // A new window waits for an address; the window's own keys (Ctrl+L) ask
  // for the bar too.
  useEffect(() => {
    if (disabled) return;
    if (url === "" || focusAsk > 0) {
      input.current?.focus();
      input.current?.select();
    }
    // Only on start and on each ask, not on every new address: `url` is
    // left out of the list on purpose.
  }, [disabled, focusAsk]);

  const open = () => {
    const typed = text.trim();
    if (typed === "") return;
    setProblem(null);
    appCall({ call: "browser_navigate", args: { input: typed } }).then(
      () => {
        setEditing(false);
        input.current?.blur();
      },
      (e: unknown) => setProblem(e instanceof Error ? e.message : String(e)),
    );
  };

  return (
    <div class="br-address">
      <div class="br-field" data-problem={problem ? "" : undefined}>
        {url !== "" && tab ? <SecurityBadge security={tab.security} /> : null}
        <input
          ref={input}
          type="text"
          inputMode="url"
          class="br-input"
          aria-label="Address"
          placeholder="Type a web address"
          spellcheck={false}
          autoComplete="off"
          autoCapitalize="off"
          dir="ltr"
          disabled={disabled}
          value={text}
          onFocus={() => input.current?.select()}
          onInput={(e) => {
            setText(e.currentTarget.value);
            setEditing(true);
            setProblem(null);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") {
              e.preventDefault();
              open();
            } else if (e.key === "Escape") {
              e.preventDefault();
              setEditing(false);
              setProblem(null);
              setText(url);
            }
          }}
          onBlur={() => {
            if (text === url) setEditing(false);
          }}
        />
      </div>
      {problem ? (
        <p class="br-problem" role="alert">
          {problem}
        </p>
      ) : null}
    </div>
  );
}
