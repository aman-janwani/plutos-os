import { IconRefresh, IconWarn } from "./icons";
import { useAppState, useNow, useStore } from "./hooks";

function ago(ms: number): string {
  const s = Math.max(0, Math.round(ms / 1000));
  if (s < 5) return "just now";
  if (s < 60) return `${s} seconds ago`;
  const m = Math.round(s / 60);
  return m === 1 ? "a minute ago" : `${m} minutes ago`;
}

export function ScreenTab() {
  const s = useAppState();
  const { actions } = useStore();
  const now = useNow(5000);
  const shot = s.shot;
  const url = "url" in shot ? shot.url : undefined;
  const at = "at" in shot ? shot.at : undefined;
  const loading = shot.status === "loading";
  return (
    <section class="screen" aria-label="Screen">
      <div class={`frame${loading ? " is-loading" : ""}`}>
        {url ? (
          <img src={url} alt="The computer's screen. Private parts are covered." width={shot.status === "ready" ? shot.width : undefined} height={shot.status === "ready" ? shot.height : undefined} />
        ) : (
          <div class="frame-empty">
            {shot.status === "error" ? <IconWarn /> : null}
            <p>{shot.status === "error" ? shot.message : loading ? "Looking at the screen…" : "No picture yet."}</p>
          </div>
        )}
      </div>
      {shot.status === "error" && url && (
        <p class="result is-bad" role="alert">
          {shot.message}
        </p>
      )}
      <p class="caption">{at ? `Taken ${ago(now - at)}. Private parts are covered.` : "Private parts of the screen are covered."}</p>
      <button class="btn btn-primary btn-wide" type="button" disabled={loading || s.conn !== "live"} onClick={() => void actions.refreshScreen()}>
        <IconRefresh /> {loading ? "Taking a picture…" : url ? "Refresh" : "Take a picture"}
      </button>
    </section>
  );
}
