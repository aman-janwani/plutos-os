import { useState } from "preact/hooks";
import { Mark, IconQuestion, IconScreen, IconTasks } from "./icons";
import { useAppState, useStore } from "./hooks";
import { Questions } from "./Questions";
import { ScreenTab } from "./ScreenTab";
import { Tasks } from "./Tasks";
import type { AppState, Tab } from "../state/app";

function statusLine(s: AppState): { text: string; live: boolean } {
  if (!s.online) return { text: "This phone is offline", live: false };
  switch (s.conn) {
    case "live":
      return { text: "Connected", live: true };
    case "connecting":
      return { text: "Connecting…", live: false };
    case "offline":
      return { text: "Reconnecting…", live: false };
    case "unreachable":
      return { text: "Can't reach it", live: false };
    default:
      return { text: "Removed", live: false };
  }
}

export function Banner({ s }: { s: AppState }) {
  const { actions } = useStore();
  const [sure, setSure] = useState(false);
  if (!s.online) {
    return (
      <div class="banner" role="status">
        No connection. This phone will reconnect when the network is back.
      </div>
    );
  }
  if (s.conn === "unreachable") {
    return (
      <div class="banner banner-bad" role="alert">
        <p>
          Can't reach {s.computerName || "your computer"}. It may be switched off, or this phone may have been removed.
        </p>
        <div class="row">
          <button class="btn btn-small" type="button" onClick={() => actions.wake()}>
            Try again
          </button>
          {sure ? (
            <button class="btn btn-small btn-danger" type="button" onClick={() => void actions.forget()}>
              Forget this computer
            </button>
          ) : (
            <button class="btn btn-small btn-quiet" type="button" onClick={() => setSure(true)}>
              Forget it…
            </button>
          )}
        </div>
      </div>
    );
  }
  if (s.conn === "offline" || s.conn === "connecting") {
    return (
      <div class="banner" role="status">
        {s.conn === "offline" ? `Lost the connection to ${s.computerName || "your computer"}. Reconnecting…` : `Connecting to ${s.computerName || "your computer"}…`}
      </div>
    );
  }
  return null;
}

export function Main() {
  const s = useAppState();
  const { actions } = useStore();
  const [menu, setMenu] = useState(false);
  const line = statusLine(s);
  const tabs: { id: Tab; label: string; icon: () => preact.JSX.Element }[] = [
    { id: "tasks", label: "Tasks", icon: IconTasks },
    { id: "questions", label: "Questions", icon: IconQuestion },
    { id: "screen", label: "Screen", icon: IconScreen },
  ];
  return (
    <div class="app">
      <header class="top">
        <Mark size={30} />
        <div class="top-name">
          <span class="top-computer">{s.computerName || "Your computer"}</span>
          <span class={`top-status${line.live ? " is-live" : ""}`}>
            <span class="pip" aria-hidden="true" />
            {line.text}
            {s.level === "view_only" ? " · View only" : ""}
          </span>
        </div>
        <button class="icon-btn" type="button" aria-label="This phone's settings" aria-expanded={menu} onClick={() => setMenu(!menu)}>
          <span class="dots" aria-hidden="true" />
        </button>
      </header>
      {menu && (
        <div class="sheet" role="dialog" aria-label="This phone">
          <p>
            Paired with <b>{s.computerName || "your computer"}</b>. {s.level === "view_only" ? "This phone can look but not change anything." : "This phone can send tasks and answer questions."}
          </p>
          <button
            class="btn btn-danger"
            type="button"
            onClick={() => {
              setMenu(false);
              void actions.forget();
            }}
          >
            Forget this computer
          </button>
          <p class="hint">This only removes it from this phone. To stop it from the computer's side, remove the phone in Plutos settings.</p>
        </div>
      )}
      <Banner s={s} />
      <main class="content">
        <h1 class="sr-only">{tabs.find((t) => t.id === s.tab)?.label}</h1>
        {s.tab === "tasks" && <Tasks />}
        {s.tab === "questions" && <Questions />}
        {s.tab === "screen" && <ScreenTab />}
      </main>
      <nav class="tabs" aria-label="Sections">
        {tabs.map((t) => (
          <button key={t.id} type="button" class={`tab${s.tab === t.id ? " is-on" : ""}`} aria-current={s.tab === t.id ? "page" : undefined} onClick={() => actions.setTab(t.id)}>
            <span class="tab-icon">
              <t.icon />
              {t.id === "questions" && s.questions.length > 0 && (
                <span class="badge" aria-label={`${s.questions.length} waiting`}>
                  {s.questions.length}
                </span>
              )}
            </span>
            <span class="tab-label">{t.label}</span>
          </button>
        ))}
      </nav>
    </div>
  );
}
