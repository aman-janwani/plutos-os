// The first-run question (Task 45c, D4): which search engine to use. The
// host sends the list with DuckDuckGo, the engine that doesn't track, first;
// it is chosen until the person picks another.
import { useEffect, useRef, useState } from "preact/hooks";
import type { EngineView } from "../../gen/apps/EngineView";
import { appCall } from "../../lib/appbridge";
import { Button } from "../../lib/components/Button";

export const FIRST_RUN_QUESTION = "Which search engine should Plutos Browser use?";

export function FirstRun({ engines, onDone }: { engines: EngineView[]; onDone: () => void }) {
  const [picked, setPicked] = useState(engines[0]?.id ?? "");
  const [busy, setBusy] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    box.current?.querySelector<HTMLInputElement>("input:checked")?.focus();
  }, []);
  const done = () => {
    setBusy(true);
    appCall({ call: "browser_first_run", args: { engine: picked } }).then(onDone, (e: unknown) => {
      setBusy(false);
      console.log(`browser: browser_first_run failed: ${e instanceof Error ? e.message : String(e)}`);
    });
  };
  return (
    <div class="browser-scrim">
      <div class="browser-first-run" role="dialog" aria-modal="true" aria-labelledby="browser-first-run-q" ref={box}>
        <h2 id="browser-first-run-q">{FIRST_RUN_QUESTION}</h2>
        <fieldset class="browser-engines">
          <legend class="sr-only">Search engines</legend>
          {engines.map((e) => (
            <label key={e.id} class="browser-engine">
              <input
                type="radio"
                name="browser-engine"
                value={e.id}
                checked={picked === e.id}
                onChange={() => setPicked(e.id)}
              />
              <span>{e.name}</span>
            </label>
          ))}
        </fieldset>
        <div class="browser-first-run-actions">
          <Button primary busy={busy} onClick={done}>
            Continue
          </Button>
        </div>
      </div>
    </div>
  );
}
