// The address bar: shows where the front page is and opens what is typed
// (an address, or words to search for: the host decides, Task 45c). While
// the person edits, a new state never overwrites what they type; Escape
// puts the page's own address back. The lock says how safe the connection
// is, in plain words (Task 45b). Suggestions come from the host's
// browser_suggest, which reads this computer's history and bookmarks only.
// The key icon (Task 45i) shows when the person focused a password field on
// a site with saved sign-ins; it opens the fill window, which only the
// person can use.
import { useEffect, useRef, useState } from "preact/hooks";
import type { Security } from "../../gen/apps/Security";
import type { Suggestion } from "../../gen/apps/Suggestion";
import type { TabView } from "../../gen/apps/TabView";
import { appCall } from "../../lib/appbridge";
import { SUGGESTIONS_ID, Suggestions, inputOf, optionId, useSuggestions } from "./Suggestions";

const LOCK = "M6.5 9V7a3.5 3.5 0 0 1 7 0v2M5.5 9h9v7h-9z";
const WARN = "M10 3.5 17 16H3zM10 8.5v3.5M10 14v.01";
const KEY = "M12.5 8.5a3 3 0 1 0-2.9 3H11l1 1h1.5v1.5H15V16h1.5v-2.2l-3.1-3.1a3 3 0 0 0-.9-2.2z";

const SECURITY: Record<Security, { label: string; text: string | null; d: string }> = {
  secure: { label: "Secure connection", text: null, d: LOCK },
  not_secure: { label: "Not secure", text: "Not secure", d: WARN },
  error: { label: "Not safe: this site's certificate isn't valid", text: "Not safe", d: WARN },
};

export function SecurityBadge({ security }: { security: Security }) {
  const s = SECURITY[security] ?? SECURITY.not_secure;
  return (
    <span class="br-security" data-security={security} data-testid="security" role="img" aria-label={s.label} title={s.label}>
      <svg class="br-icon" viewBox="0 0 20 20" aria-hidden="true" focusable="false">
        <path d={s.d} />
      </svg>
      {s.text ? <span aria-hidden="true">{s.text}</span> : null}
    </span>
  );
}

/** The key icon: opens the fill window for the site's saved sign-ins. */
export function SignInKey() {
  return (
    <button
      type="button"
      class="br-key br-sign-in"
      aria-label="Saved sign-ins"
      title="Saved sign-ins"
      onClick={() => appCall({ call: "browser_key" }).catch(() => undefined)}
    >
      <svg class="br-icon" viewBox="0 0 20 20" aria-hidden="true" focusable="false">
        <path d={KEY} />
      </svg>
    </button>
  );
}

export function AddressBar({
  tab,
  disabled,
  focusAsk,
  keyOffered,
}: {
  tab: TabView | null;
  disabled: boolean;
  focusAsk: number;
  keyOffered: boolean;
}) {
  const url = tab?.url ?? "";
  const input = useRef<HTMLInputElement>(null);
  const [text, setText] = useState(url);
  const [editing, setEditing] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  // What is being typed, for suggestions; null while the bar shows the page.
  const typed = editing ? text : null;
  const items = useSuggestions(typed);
  const [active, setActive] = useState(-1);
  const open = editing && items.length > 0;

  useEffect(() => setActive(-1), [items]);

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

  const go = (what: string) => {
    const typed = what.trim();
    if (typed === "") return;
    setProblem(null);
    setActive(-1);
    appCall({ call: "browser_navigate", args: { input: typed } }).then(
      () => {
        setEditing(false);
        input.current?.blur();
      },
      (e: unknown) => setProblem(e instanceof Error ? e.message : String(e)),
    );
  };
  const pick = (s: Suggestion) => go(inputOf(s));
  const back = () => {
    setEditing(false);
    setProblem(null);
    setActive(-1);
    setText(url);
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
          role="combobox"
          aria-label="Address"
          aria-autocomplete="list"
          aria-expanded={open}
          aria-controls={open ? SUGGESTIONS_ID : undefined}
          aria-activedescendant={open && active >= 0 ? optionId(active) : undefined}
          aria-keyshortcuts="Control+L"
          placeholder="Search or type an address"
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
            if (e.key === "ArrowDown" || e.key === "ArrowUp") {
              if (!open) return;
              e.preventDefault();
              const n = items.length;
              setActive((a) => (e.key === "ArrowDown" ? (a + 1) % n : a <= 0 ? n - 1 : a - 1));
            } else if (e.key === "Enter") {
              e.preventDefault();
              const s = open && active >= 0 ? items[active] : undefined;
              if (s) pick(s);
              else go(text);
            } else if (e.key === "Escape") {
              e.preventDefault();
              back();
            }
          }}
          onBlur={() => {
            if (text === url) setEditing(false);
          }}
        />
        {keyOffered && !disabled ? <SignInKey /> : null}
      </div>
      {open && <Suggestions items={items} active={active} onPick={pick} />}
      {problem ? (
        <p class="br-problem" role="alert">
          {problem}
        </p>
      ) : null}
    </div>
  );
}
