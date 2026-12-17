// The bar's side of the channel to the Mac app (mac/app/src/calls.rs): calls
// go out as JSON text through wry's `window.ipc.postMessage`, events come in
// as JSON text through `window.__plutos.onEvent`. Nothing comes back from a
// call; the app answers with events.
import type { MacCall } from "../../gen/mac/MacCall";
import type { MacEvent } from "../../gen/mac/MacEvent";

declare global {
  interface Window {
    /** wry's message handler. */
    ipc?: { postMessage(message: string): void };
    /** What the app calls with each event. */
    __plutos?: { onEvent(text: string): void };
  }
}

export function send(c: MacCall) {
  window.ipc?.postMessage(JSON.stringify(c));
}

/** Calls `on` with each event from the app; text that isn't JSON is dropped. */
export function listen(on: (e: MacEvent) => void) {
  window.__plutos = {
    onEvent(text: string) {
      let e: MacEvent;
      try {
        e = JSON.parse(text) as MacEvent;
      } catch {
        return;
      }
      on(e);
    },
  };
}
