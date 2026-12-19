// One app's page (board: PvAppStore): its icon, name and one line; the one
// Install button beside them; what it may do (the strongest first) as rows;
// and where to get it as rows, the chosen source on the chosen fill (a choice
// when the app is in several sources). The question itself appears on the
// dock, never here.
import { useEffect, useRef, useState } from "preact/hooks";
import { appCall } from "../../lib/appbridge";
import { Button } from "../../lib/components/Button";
import {
  type Ask,
  type DetailView,
  type EntryView,
  type Pending,
  type RowView,
  type Source,
  sourceKey,
  WAITING_WORDS,
} from "./types";

interface Props {
  entry: EntryView;
  row: RowView | null;
  icon: string;
  pending: Pending | null;
  /** The apps installed now, as `source:id` keys. */
  installed: Set<string>;
  onBack(): void;
  onSource(entry: EntryView): void;
  ask: Ask;
}

/** Where to get it: one row a source, a radio group (one tab stop, arrows move
    the choice), the chosen row on the chosen fill. */
function Sources({ all, chosen, onPick }: { all: EntryView[]; chosen: EntryView; onPick(e: EntryView): void }) {
  const refs = useRef<(HTMLButtonElement | null)[]>([]);
  const current = all.findIndex((e) => e.source === chosen.source);

  const pick = (i: number, focus: boolean) => {
    const e = all[i];
    if (!e) return;
    if (focus) refs.current[i]?.focus();
    if (e.source !== chosen.source) onPick(e);
  };
  const onKeyDown = (ev: KeyboardEvent, i: number) => {
    const n = all.length;
    let next: number | null = null;
    if (ev.key === "ArrowDown" || ev.key === "ArrowRight") next = (i + 1) % n;
    else if (ev.key === "ArrowUp" || ev.key === "ArrowLeft") next = (i - 1 + n) % n;
    else if (ev.key === "Home") next = 0;
    else if (ev.key === "End") next = n - 1;
    if (next !== null) {
      ev.preventDefault();
      pick(next, true);
    }
  };

  return (
    <div class="lines sources" role="radiogroup" aria-labelledby="store-where">
      {all.map((e, i) => {
        const checked = i === current;
        return (
          <button
            key={e.source}
            type="button"
            role="radio"
            class="line source-line"
            data-part="source"
            ref={(el) => {
              refs.current[i] = el;
            }}
            aria-checked={checked ? "true" : "false"}
            tabIndex={checked || (current < 0 && i === 0) ? 0 : -1}
            onClick={() => pick(i, false)}
            onKeyDown={(ev) => onKeyDown(ev, i)}
          >
            <span class="line-words">{e.source_label}</span>
            <span class="line-answer">
              {e.size_text !== "" ? <span>{e.size_text}</span> : null}
              {e.verified ? <span class="verified">Verified publisher</span> : null}
            </span>
          </button>
        );
      })}
    </div>
  );
}

export function Detail({ entry, row, icon, pending, installed, onBack, onSource, ask }: Props) {
  const [detail, setDetail] = useState<DetailView | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setDetail(null);
    setError(null);
    let live = true;
    appCall({ call: "store_detail", args: { source: entry.source as Source, id: entry.id } }).then(
      (d) => {
        if (live) setDetail(d as DetailView);
      },
      (e: unknown) => {
        if (live) setError(e instanceof Error ? e.message : String(e));
      },
    );
    return () => {
      live = false;
    };
  }, [entry.source, entry.id]);

  const all = row ? [row.default, ...row.others] : [entry];
  const key = sourceKey(entry.source, entry.id);
  const isInstalled = installed.has(key);
  const mine = pending?.key === key;
  const busy = pending !== null;
  const source = entry.source as Source;

  return (
    <article class="detail" aria-label={detail?.name ?? entry.name}>
      <button type="button" class="back" onClick={onBack}>
        Back
      </button>
      <header class="detail-head">
        <img class="app-icon big" src={icon} alt="" width={88} height={88} />
        <div class="detail-title">
          <h2 data-part="name">{detail?.name ?? entry.name}</h2>
          {entry.summary !== "" ? <p class="detail-sum">{entry.summary}</p> : null}
        </div>
        <div class="actions">
          {isInstalled ? (
            <>
              <span class="installed-mark">Installed</span>
              <Button
                busy={busy}
                onClick={() => void ask(key, { call: "store_remove", args: { source, id: entry.id } })}
              >
                Remove
              </Button>
            </>
          ) : (
            <Button
              primary
              busy={busy || detail === null}
              onClick={() => void ask(key, { call: "store_install", args: { source, id: entry.id } })}
            >
              Install
            </Button>
          )}
        </div>
      </header>
      {mine ? (
        <p class={pending?.waiting ? "waiting needs" : "waiting"} role="status">
          {pending?.waiting ? WAITING_WORDS : "Asking…"}
        </p>
      ) : null}

      {error !== null ? (
        <p key="error" class="error" role="alert">
          {error}
        </p>
      ) : detail === null ? (
        <p key="hint" class="hint" role="status">
          Getting the details…
        </p>
      ) : (
        <section key="can" class="part" aria-labelledby="store-can">
          <h3 id="store-can">What it can do</h3>
          {(detail.answers ?? []).length > 0 ? (
            // As drawn (PvAppStore): what it may do, and the answer for this app.
            <ul class="lines perms" aria-labelledby="store-can">
              {(detail.answers ?? []).map((a) => (
                <li key={a.what} class="line perm" data-level={a.level}>
                  <span>{a.what}</span>
                  <span class="line-answer">{a.answer}</span>
                </li>
              ))}
            </ul>
          ) : (
            <ul class="lines perms" aria-labelledby="store-can">
              {detail.permissions.length === 0 ? <li class="line perm quiet-line">Nothing special.</li> : null}
              {detail.permissions.map((p) => (
                <li key={p.words} class="line perm" data-level={p.level}>
                  {p.words}
                </li>
              ))}
            </ul>
          )}
          {detail.needs_snap_service && !isInstalled ? (
            <p class="snapd" data-part="snapd">
              First this installs the Snap service
            </p>
          ) : null}
        </section>
      )}

      {/* Keyed, as the part above it changes kind while the details load:
          the rows stay the same nodes, so the chosen one keeps the focus. */}
      <section key="where" class="part" aria-labelledby="store-where">
        <h3 id="store-where">Where to get it</h3>
        <Sources all={all} chosen={entry} onPick={onSource} />
        {detail !== null && (detail.download_text !== "" || detail.installed_text !== "") ? (
          <p class="sizes">
            {detail.download_text !== "" ? <span>Download: {detail.download_text}</span> : null}
            {detail.installed_text !== "" ? <span>Takes up: {detail.installed_text}</span> : null}
          </p>
        ) : null}
      </section>
    </article>
  );
}
