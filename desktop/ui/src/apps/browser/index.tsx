// Plutos Browser's chrome: the page above the web pages, in the chrome's own
// web context (never the pages'). It shows what the host says (the
// browser_state, browser_first_run and browser_update events) and sends what
// the person does; it keeps nothing.
//
// Task 45c's part: the tab strip, the address bar's suggestions, the
// first-run choice and the restart bar. Task 45b's window, chrome and address
// bar (Chrome.tsx, AddressBar.tsx) take this page over when the two meet; the
// small address bar below is only what 45c needs until then.
import { useEffect, useState } from "preact/hooks";
import type { BrowserFirstRun } from "../../gen/apps/BrowserFirstRun";
import type { BrowserResendAsk } from "../../gen/apps/BrowserResendAsk";
import type { BrowserState } from "../../gen/apps/BrowserState";
import type { BrowserUpdate } from "../../gen/apps/BrowserUpdate";
import type { Suggestion } from "../../gen/apps/Suggestion";
import { appCall, onHostEvent } from "../../lib/appbridge";
import { type AppApi, startApp } from "../_shell";
import "./browser.css";
import { FirstRun } from "./FirstRun";
import { ResendBar } from "./ResendBar";
import { RestartBar } from "./RestartBar";
import { SUGGESTIONS_ID, Suggestions, inputOf, optionId, useSuggestions } from "./Suggestions";
import { Tabs, tabLabel } from "./Tabs";

const EMPTY: BrowserState = { window: 0, tabs: [], front: 0, refused: false };

function navigate(input: string) {
  appCall({ call: "browser_navigate", args: { input } }).catch((e: unknown) =>
    console.log(`browser: browser_navigate failed: ${e instanceof Error ? e.message : String(e)}`),
  );
}

function AddressBar({ url }: { url: string }) {
  // What is being typed; null while the bar shows the front tab's address.
  const [typed, setTyped] = useState<string | null>(null);
  const [active, setActive] = useState(-1);
  const items = useSuggestions(typed);
  const open = typed !== null && items.length > 0;

  useEffect(() => setActive(-1), [items]);

  const done = () => {
    setTyped(null);
    setActive(-1);
  };
  const pick = (s: Suggestion) => {
    navigate(inputOf(s));
    done();
  };
  const onKey = (e: KeyboardEvent) => {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      if (!open) return;
      e.preventDefault();
      const n = items.length;
      setActive((a) => (e.key === "ArrowDown" ? (a + 1) % n : a <= 0 ? n - 1 : a - 1));
    } else if (e.key === "Enter") {
      e.preventDefault();
      const s = open && active >= 0 ? items[active] : undefined;
      if (s) pick(s);
      else if (typed?.trim()) {
        navigate(typed.trim());
        done();
      }
    } else if (e.key === "Escape") {
      e.preventDefault();
      done();
    }
  };

  return (
    <div class="browser-address">
      <input
        type="text"
        class="browser-address-input"
        role="combobox"
        aria-label="Address"
        aria-autocomplete="list"
        aria-expanded={open}
        aria-controls={open ? SUGGESTIONS_ID : undefined}
        aria-activedescendant={open && active >= 0 ? optionId(active) : undefined}
        aria-keyshortcuts="Control+L"
        autocomplete="off"
        spellcheck={false}
        placeholder="Search or type an address"
        value={typed ?? url}
        onInput={(e) => setTyped((e.target as HTMLInputElement).value)}
        onKeyDown={onKey}
        onBlur={done}
      />
      {open && <Suggestions items={items} active={active} onPick={pick} />}
    </div>
  );
}

function Browser({ app }: { app: AppApi }) {
  const [state, setState] = useState<BrowserState>(EMPTY);
  const [firstRun, setFirstRun] = useState<BrowserFirstRun | null>(null);
  const [restart, setRestart] = useState(false);
  const [restartNote, setRestartNote] = useState<string | undefined>(undefined);
  const [resend, setResend] = useState<BrowserResendAsk | null>(null);

  useEffect(
    () =>
      onHostEvent((e) => {
        const ev = e as { event?: string; data?: unknown };
        if (ev.event === "browser_state" && ev.data) setState(ev.data as BrowserState);
        else if (ev.event === "browser_first_run" && ev.data) setFirstRun(ev.data as BrowserFirstRun);
        else if (ev.event === "browser_update" && ev.data) {
          const u = ev.data as BrowserUpdate;
          setRestart(u.restart);
          setRestartNote(u.note);
        }
        else if (ev.event === "browser_resend" && ev.data) setResend(ev.data as BrowserResendAsk);
      }),
    [],
  );

  const front = state.tabs.find((t) => t.id === state.front);
  const title = front ? tabLabel(front) : "Plutos Browser";
  useEffect(() => app.setTitle(title), [app, title]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey && !e.shiftKey && !e.altKey && e.key.toLowerCase() === "l") {
        e.preventDefault();
        document.querySelector<HTMLInputElement>(".browser-address-input")?.select();
      }
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  return (
    <div class="browser">
      {restart && <RestartBar note={restartNote} />}
      <Tabs tabs={state.tabs} front={state.front} />
      <AddressBar url={front?.url ?? ""} />
      {resend && <ResendBar ask={resend} onDone={() => setResend(null)} />}
      {firstRun && <FirstRun engines={firstRun.engines} onDone={() => setFirstRun(null)} />}
    </div>
  );
}

startApp((app) => <Browser app={app} />);
