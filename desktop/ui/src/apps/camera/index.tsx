// Camera (board: "Camera: photo, video, scan, call"). The live picture is drawn by the window
// itself, above this page, so no video passes through here: this page holds only the controls.
// The camera is on only while this window is showing. Everything stays on this device.
import { useCallback, useEffect, useState } from "preact/hooks";
import { appCall, onHostEvent } from "@plutos/app/appbridge";
import { type AppApi, startApp } from "@plutos/app";
import { CallCheck } from "./CallCheck";
import { Controls } from "./Controls";
import { NO_SCAN, Scan, type ScanCount } from "./Scan";
import "./camera.css";
import { type CamMode, type CamState, MODES, words } from "./types";

function Camera({ app }: { app: AppApi }) {
  const [mode, setMode] = useState<CamMode>("photo");
  const [state, setState] = useState<CamState>({ kind: "ready", text: "" });
  const [on, setOn] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const [card, setCard] = useState<string | null>(null);
  // The host holds the scanned pages until Finish or Throw away, whichever mode is shown.
  const [scan, setScan] = useState<ScanCount>(NO_SCAN);

  useEffect(() => {
    app.setTitle("Camera");
  }, [app]);

  const start = useCallback(() => {
    setCard(null);
    appCall({ call: "camera_start" }).then(
      () => setOn(true),
      (e: unknown) => {
        setOn(false);
        setCard(words(e));
      },
    );
  }, []);

  useEffect(() => {
    start();
    return onHostEvent((e) => {
      const ev = e as { event?: string; data?: CamState };
      if (ev.event !== "camera_state" || !ev.data) return;
      setState(ev.data);
      if (ev.data.kind === "lost" || ev.data.kind === "error") {
        setOn(false);
        setCard(ev.data.text);
      } else if (ev.data.kind === "ready" && ev.data.text) {
        setNotice(ev.data.text);
      }
    });
  }, [start]);

  const pick = (m: CamMode) => {
    if (m === mode) return;
    setMode(m);
    setNotice(null);
    appCall({ call: "camera_mode", args: { mode: m } }).then(
      (r) => {
        const saved = (r as { saved?: string | null } | null)?.saved;
        if (saved) setNotice(`Saved ${saved} in Videos.`);
        if (!on && !card) start();
      },
      (e: unknown) => setCard(words(e)),
    );
  };

  const onKeys = (e: KeyboardEvent) => {
    const at = MODES.findIndex((m) => m.id === mode);
    const to = e.key === "ArrowRight" ? at + 1 : e.key === "ArrowLeft" ? at - 1 : null;
    if (to === null) return;
    e.preventDefault();
    const next = MODES[(to + MODES.length) % MODES.length]?.id ?? mode;
    pick(next);
    document.getElementById(`cam-tab-${next}`)?.focus();
  };

  const fail = useCallback((text: string) => setNotice(text), []);
  const saved = useCallback((text: string) => setNotice(text), []);

  return (
    <div class="camera">
      {/* One dark strip under the picture, as drawn: the modes, then the
          shutter, then "On this device only". Scan and the call check need
          more room, so their controls take the row under the modes. */}
      <div class="cam-strip" data-mode={mode}>
        <div class="cam-tabs" role="tablist" aria-label="Camera" onKeyDown={onKeys}>
          {MODES.map((m) => (
            <button
              key={m.id}
              id={`cam-tab-${m.id}`}
              type="button"
              role="tab"
              class="cam-key"
              aria-selected={mode === m.id}
              tabIndex={mode === m.id ? 0 : -1}
              onClick={() => pick(m.id)}
            >
              {m.label}
            </button>
          ))}
        </div>
        {card ? (
          <div class="cam-card" role="alert">
            <p dir="auto">{card}</p>
            <button type="button" class="cam-key" onClick={start}>
              Try again
            </button>
          </div>
        ) : (
          <div class="cam-body" role="tabpanel" aria-label={MODES.find((m) => m.id === mode)?.label}>
            {mode === "photo" || mode === "video" ? (
              <Controls mode={mode} state={state} ready={on} onSaved={saved} onError={fail} />
            ) : null}
            {mode === "scan" ? <Scan ready={on} count={scan} onCount={setScan} onSaved={saved} onError={fail} /> : null}
            {mode === "call" ? <CallCheck ready={on} /> : null}
          </div>
        )}
        <span class="cam-device">On this device only</span>
      </div>
      {notice && !card ? (
        <p class="cam-notice" role="status">
          <span dir="auto">{notice}</span>
          <button type="button" class="cam-key" onClick={() => setNotice(null)}>
            OK
          </button>
        </p>
      ) : null}
    </div>
  );
}

startApp((app) => <Camera app={app} />, { look: "light" });
