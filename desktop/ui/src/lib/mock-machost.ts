// A stand-in for the Mac app (mac/app), for UI tests only (never bundled into
// a page). tests/harness.ts bundles this file and installs it before the bar's
// own scripts: it plays wry's `window.ipc`, records every call the page makes
// (parsed, so a test sees exactly what was sent), and sends the app's events
// through the page's own `window.__plutos.onEvent`, as JSON text.
import type { MacCall } from "../gen/mac/MacCall";
import type { MacEvent } from "../gen/mac/MacEvent";
// For the `window.ipc` and `window.__plutos` declarations.
import type {} from "../surfaces/macbar/host";

export interface MockMacHost {
  /** Every call's body, in the order the page made them. */
  calls: MacCall[];
  /** Every event sent to the page, in order. */
  events: MacEvent[];
  /** Sends an event to the page, as the app does. */
  emit(e: MacEvent): void;
  /** Forgets the calls recorded so far. */
  clear(): void;
}

declare global {
  interface Window {
    __mockMac?: MockMacHost;
  }
}

const mock: MockMacHost = {
  calls: [],
  events: [],
  emit(e: MacEvent) {
    mock.events.push(e);
    window.__plutos?.onEvent(JSON.stringify(e));
  },
  clear() {
    mock.calls.length = 0;
  },
};

window.__mockMac = mock;
window.ipc = {
  postMessage(message: string) {
    mock.calls.push(JSON.parse(message) as MacCall);
  },
};
