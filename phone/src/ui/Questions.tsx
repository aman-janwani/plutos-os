import { useAppState, useNow, useStore } from "./hooks";
import type { Question } from "../state/app";

const TOTAL = 10 * 60_000;

function left(ms: number): string {
  const s = Math.max(0, Math.ceil(ms / 1000));
  const m = Math.floor(s / 60);
  return m > 0 ? `${m} min ${s % 60 ? `${s % 60} s` : ""}`.trim() : `${s} s`;
}

function Card({ q, now, can }: { q: Question; now: number; can: boolean }) {
  const { actions } = useStore();
  const remaining = q.deadline - now;
  const fraction = Math.min(1, Math.max(0, remaining / TOTAL));
  const busy = q.busy !== undefined;
  return (
    <article class="card" aria-label={q.summary}>
      <div class="card-meta">
        {q.where && <span class={`place place-${q.where}`}>{q.where === "cloud" ? "In the cloud" : "On this computer"}</span>}
        <span class="left">{left(remaining)} left</span>
      </div>
      <h2 class="card-title">{q.summary}</h2>
      {q.details.length > 0 && (
        <ul class="details">
          {q.details.map((d, i) => (
            <li key={i}>{d}</li>
          ))}
        </ul>
      )}
      <div class="timer" aria-hidden="true">
        <span style={{ transform: `scaleX(${fraction})` }} />
      </div>
      {q.error && (
        <p class="result is-bad" role="alert">
          {q.error}
        </p>
      )}
      {can ? (
        <div class="answers">
          <button class="btn btn-outline" type="button" disabled={busy} onClick={() => void actions.answer(q.id, false)}>
            {q.busy === "decline" ? "Declining…" : "Decline"}
          </button>
          <button class="btn btn-primary" type="button" disabled={busy} onClick={() => void actions.answer(q.id, true)}>
            {q.busy === "approve" ? "Working…" : q.approveLabel}
          </button>
        </div>
      ) : (
        <p class="hint">This phone can look but not answer. Answer on your computer.</p>
      )}
    </article>
  );
}

export function Questions() {
  const s = useAppState();
  const now = useNow(1000, () => Date.now());
  return (
    <section class="questions" aria-label="Questions">
      {s.questions.length === 0 ? (
        <div class="empty">
          <span class="calm" aria-hidden="true" />
          <h2 class="empty-title">Nothing is waiting for you</h2>
          <p>When Plutos needs a yes or no, it shows up here.</p>
        </div>
      ) : (
        s.questions.map((q) => <Card key={q.id} q={q} now={now} can={s.level === "view_and_approve"} />)
      )}
    </section>
  );
}
