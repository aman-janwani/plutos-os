// Installed apps and the apps Pikko made. Removing either one is a question
// on the dock, not a button that deletes.
import { Button } from "../../lib/components/Button";
import { type Ask, type InstalledApp, type MadeAppView, type Pending, sourceKey, WAITING_WORDS } from "./types";

function Waiting({ pending, id }: { pending: Pending | null; id: string }) {
  return pending?.key === id ? (
    <span class={pending.waiting ? "waiting needs" : "waiting"} role="status">
      {pending.waiting ? WAITING_WORDS : "Asking…"}
    </span>
  ) : null;
}

export function Installed({
  apps,
  failed,
  pending,
  ask,
  onOpen,
}: {
  apps: InstalledApp[] | null;
  failed: string[];
  pending: Pending | null;
  ask: Ask;
  onOpen(app: InstalledApp): void;
}) {
  return (
    <section class="installed" aria-label="Installed">
      {failed.length > 0 ? (
        <p class="note" role="status">
          Some apps couldn't be listed right now.
        </p>
      ) : null}
      {apps === null ? (
        <p class="hint" role="status">
          Getting your apps…
        </p>
      ) : apps.length === 0 ? (
        <p class="empty">Nothing installed from the store yet.</p>
      ) : (
        <ul class="rows" aria-label="Installed apps">
          {apps.map((a) => {
            const key = sourceKey(a.source, a.id);
            return (
              <li key={key} class="row">
                <button type="button" class="row-main" onClick={() => onOpen(a)}>
                  <img class="app-icon" src={a.icon} alt="" width={48} height={48} />
                  <span class="row-text">
                    <span class="row-name">{a.name}</span>
                    <span class="row-meta">
                      <span class="source">{a.source_label}</span>
                    </span>
                  </span>
                </button>
                <Waiting pending={pending} id={key} />
                <Button
                  busy={pending !== null}
                  aria-label={`Remove ${a.name}`}
                  onClick={() => void ask(key, { call: "store_remove", args: { source: a.source, id: a.id } })}
                >
                  Remove
                </Button>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

export function MadeApps({
  apps,
  pending,
  ask,
}: {
  apps: MadeAppView[] | null;
  pending: Pending | null;
  ask: Ask;
}) {
  return (
    <section class="installed" aria-label="Made for you">
      {apps === null ? (
        <p class="hint" role="status">
          Getting your apps…
        </p>
      ) : apps.length === 0 ? (
        <p class="empty">Apps Plutos makes for you will show up here. Ask Plutos to make one.</p>
      ) : (
        <ul class="rows" aria-label="Apps made for you">
          {apps.map((a) => {
            const key = `made:${a.id}`;
            return (
              <li key={a.id} class="row">
                <span class="row-main static">
                  <img class="app-icon" src="pikko://app/store/generic.svg" alt="" width={48} height={48} />
                  <span class="row-text">
                    <span class="row-name">{a.name}</span>
                    <span class="row-meta">
                      <span class="source">Made for you</span>
                    </span>
                  </span>
                </span>
                <Waiting pending={pending} id={key} />
                <Button
                  busy={pending !== null}
                  aria-label={`Remove ${a.name}`}
                  onClick={() => void ask(key, { call: "store_made_remove", args: { id: a.id } })}
                >
                  Remove
                </Button>
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
