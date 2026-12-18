// Office's start page: "What are you making?", the three new-file cards, the
// templates, the Ask field, and the recent files with a filter by kind. It makes nothing
// itself: every choice is handed to the window, which opens a tab.
import { useRef, useState } from "preact/hooks";
import { KIND_COLOUR, KIND_NAME, KINDS, TEMPLATES, type Kind, type TemplateId } from "./model";

export interface RecentFile {
  token: string;
  name: string;
  kind: Kind;
  /** Unix seconds. */
  modified: number;
}

type Filter = "all" | Kind;

const FILTERS: { id: Filter; label: string }[] = [
  { id: "all", label: "All" },
  { id: "doc", label: "Documents" },
  { id: "sheet", label: "Spreadsheets" },
  { id: "slides", label: "Presentations" },
];

const CARD: Record<Kind, { hint: string; wash: string; ink: string; lines: string; accent: string }> = {
  doc: { hint: "Letters, plans and reports", wash: "linear-gradient(160deg, #DCE6FB, #8FB0FF)", ink: "#12151C", lines: "M54 30h60M54 44h72M54 56h66M54 68h44", accent: "M54 16h40v6H54z" },
  sheet: { hint: "Lists, prices and sums", wash: "linear-gradient(160deg, #F5F6F8, #E8EAEF)", ink: "#1F4FC4", lines: "M50 28h80M50 46h80M50 64h80M76 16v68M104 16v68", accent: "M110 54h12v30h-12zM88 66h12v18H88z" },
  slides: { hint: "Slides for a meeting", wash: "linear-gradient(160deg, #FFD9D6, #FF8E88)", ink: "#12151C", lines: "M98 38h30M98 52h24M98 66h28", accent: "M72 52V32a20 20 0 0 1 19 26z" },
};

/** "20 minutes ago", "2 hours ago", "yesterday", or the date. */
export function ago(modified: number, now: number): string {
  const s = Math.max(0, now - modified);
  if (s < 60) return "just now";
  if (s < 3600) return `${Math.floor(s / 60)} minute${s < 120 ? "" : "s"} ago`;
  if (s < 86_400) return `${Math.floor(s / 3600)} hour${s < 7200 ? "" : "s"} ago`;
  if (s < 172_800) return "yesterday";
  return new Date(modified * 1000).toLocaleDateString(undefined, { day: "numeric", month: "short", year: "numeric" });
}

/** A template's name inside a sentence: "letter", but "CV" stays as it is. */
const inWords = (name: string): string => (name === name.toUpperCase() ? name : name.toLowerCase());

interface Props {
  recent: RecentFile[] | null;
  /** Unix seconds, for the times. */
  now: number;
  /** Something to say above the cards (a file that can't be opened, no room). */
  notice: { text: string; bad: boolean } | null;
  /** The assistant is making a document from the Ask field. */
  making: string | null;
  onNew(kind: Kind): void;
  onTemplate(id: TemplateId): void;
  onOpen(file: RecentFile): void;
  onPick(): void;
  onAsk(text: string): void;
}

export function Home(p: Props) {
  const [filter, setFilter] = useState<Filter>("all");
  const ask = useRef<HTMLInputElement>(null);
  const rows = (p.recent ?? []).filter((r) => filter === "all" || r.kind === filter);
  const send = () => {
    const text = ask.current?.value.trim() ?? "";
    if (text !== "") p.onAsk(text);
  };
  return (
    <div class="office-home" role="tabpanel" aria-label="Home" id="office-panel-home">
      <div class="home-head">
        <h1 tabIndex={-1}>What are you making?</h1>
        <button type="button" class="pill" onClick={p.onPick}>
          <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
            <path d="M4 8a2 2 0 0 1 2-2h4l2 2h6a2 2 0 0 1 2 2v7a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z" />
          </svg>
          Open a file
        </button>
      </div>
      <p class="home-notice" role="status" data-bad={p.notice?.bad ? "true" : "false"} hidden={p.notice === null}>
        {p.notice?.text}
      </p>
      <section aria-label="Start something new">
        <h2 class="h2">Start something new</h2>
        <div class="cards">
          {KINDS.map((k) => (
            <button type="button" class="card" data-kind={k} onClick={() => p.onNew(k)} aria-label={`New ${KIND_NAME[k].toLowerCase()}`}>
              <span class="card-art" style={{ background: CARD[k].wash }}>
                <svg width="180" height="92" viewBox="0 0 180 92" aria-hidden="true">
                  <rect x="40" y="8" width="100" height="84" rx="8" fill="#FFFFFF" />
                  <path d={CARD[k].lines} stroke={CARD[k].ink} stroke-opacity="0.35" stroke-width="5" stroke-linecap="round" />
                  <path d={CARD[k].accent} fill={CARD[k].ink} />
                </svg>
              </span>
              <span class="card-text">
                <span class="card-name">{KIND_NAME[k]}</span>
                <span class="card-hint">{CARD[k].hint}</span>
              </span>
            </button>
          ))}
        </div>
      </section>
      <section aria-label="From a template">
        <h2 class="h2">From a template</h2>
        <ul class="templates">
          {TEMPLATES.map((t) => (
            <li>
              <button type="button" class="template" data-kind={t.kind} data-template={t.id} onClick={() => p.onTemplate(t.id)} aria-label={`New ${inWords(t.name)}, from a template`}>
                <span class="template-art" style={{ background: CARD[t.kind].wash }} aria-hidden="true">
                  <svg width="30" height="26" viewBox="40 8 100 84">
                    <rect x="40" y="8" width="100" height="84" rx="8" fill="#FFFFFF" />
                    <path d={CARD[t.kind].lines} stroke={CARD[t.kind].ink} stroke-opacity="0.35" stroke-width="6" stroke-linecap="round" />
                    <path d={CARD[t.kind].accent} fill={CARD[t.kind].ink} />
                  </svg>
                </span>
                <span class="template-text">
                  <span class="template-name">{t.name}</span>
                  <span class="template-hint">
                    {KIND_NAME[t.kind]}. {t.hint}
                  </span>
                </span>
              </button>
            </li>
          ))}
        </ul>
      </section>
      <form
        class="ask"
        onSubmit={(e) => {
          e.preventDefault();
          send();
        }}
      >
        <span class="orb" aria-hidden="true" />
        <input ref={ask} type="text" aria-label="Ask for something to make" placeholder="Make a …" maxLength={2000} />
        <button type="submit" class="make" disabled={p.making !== null}>
          Make it
        </button>
      </form>
      <p class="home-notice making" role="status" hidden={p.making === null}>
        {p.making}
      </p>
      <section class="recent" aria-label="Recent files">
        <div class="recent-head">
          <h2 class="h2">Recent</h2>
          <div role="radiogroup" aria-label="Show" class="filters">
            {FILTERS.map((f) => (
              <button type="button" role="radio" aria-checked={filter === f.id} class="chip" onClick={() => setFilter(f.id)}>
                {f.label}
              </button>
            ))}
          </div>
        </div>
        <ul class="recent-list">
          {rows.map((r) => (
            <li>
              <button type="button" class="recent-row" data-kind={r.kind} onClick={() => p.onOpen(r)}>
                <span class="recent-mark" aria-hidden="true">
                  <span style={{ background: KIND_COLOUR[r.kind] }} />
                </span>
                <span class="recent-name">{r.name}</span>
                <span class="recent-kind">{KIND_NAME[r.kind]}</span>
                <span class="recent-when">Edited {ago(r.modified, p.now)}</span>
              </button>
            </li>
          ))}
        </ul>
        <p class="recent-empty" hidden={rows.length > 0}>
          {p.recent === null ? "Looking for your files…" : filter === "all" ? "Nothing here yet. Make something above." : "No files of this kind yet."}
        </p>
      </section>
    </div>
  );
}
