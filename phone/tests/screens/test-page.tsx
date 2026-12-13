// The screens on made-up state, for Playwright (goldens and behaviour): built
// only with PLUTOS_PHONE_TEST=1, never into a release. The page has no
// connection to anything; `window.__plutos` sets the state and records what
// the screens asked for.
import { render } from "preact";
import type { AppState } from "../../src/state/app";
import { StoreContext, type Store } from "../../src/ui/hooks";
import { Root } from "../../src/ui/Root";
import "../../src/ui/styles.css";

const base: AppState = {
  boot: { name: "main" },
  conn: "live",
  online: true,
  computerName: "Dell XPS",
  level: "view_and_approve",
  protocol: 1,
  tab: "tasks",
  tasks: [],
  questions: [],
  shot: { status: "none" },
  phoneName: "Pixel 8",
  pushEnabled: false,
};

let state: AppState = base;
const listeners = new Set<() => void>();
const calls: unknown[][] = [];
const set = (p: Partial<AppState>) => {
  state = { ...state, ...p };
  listeners.forEach((f) => f());
};
const rec =
  (name: string, then?: () => void) =>
  async (...args: unknown[]) => {
    calls.push([name, ...args]);
    then?.();
  };

const store: Store = {
  get: () => state,
  subscribe: (f) => {
    listeners.add(f);
    return () => listeners.delete(f);
  },
  actions: {
    setTab: rec("setTab", () => undefined) as never,
    sendTask: rec("sendTask") as never,
    stopTask: rec("stopTask") as never,
    answer: rec("answer") as never,
    refreshScreen: rec("refreshScreen") as never,
    startPairing: rec("startPairing") as never,
    cancelPairing: rec("cancelPairing") as never,
    retryPairing: rec("retryPairing") as never,
    dismissPairFailure: rec("dismissPairFailure") as never,
    forget: rec("forget") as never,
    setPhoneName: ((n: string) => {
      calls.push(["setPhoneName", n]);
      set({ phoneName: n });
    }) as never,
    usePastedLink: rec("usePastedLink") as never,
    wake: rec("wake") as never,
    enablePush: rec("enablePush") as never,
  },
};
// Tab switches change the state, like the real app.
store.actions.setTab = ((t: AppState["tab"]) => {
  calls.push(["setTab", t]);
  set({ tab: t });
}) as never;

/** A made-up desktop picture (a canvas, so no image file is stored). */
function fakeDesktop(): string {
  const c = document.createElement("canvas");
  c.width = 720;
  c.height = 405;
  const g = c.getContext("2d") as CanvasRenderingContext2D;
  g.fillStyle = "#F4E6D2";
  g.fillRect(0, 0, 720, 405);
  g.fillStyle = "#2E2B33";
  g.fillRect(0, 0, 720, 22);
  g.fillStyle = "#FFFFFF";
  g.fillRect(60, 60, 400, 260);
  g.fillStyle = "#8E3B22";
  g.fillRect(60, 60, 400, 28);
  g.fillStyle = "#C98E62";
  for (let i = 0; i < 6; i++) g.fillRect(84, 110 + i * 32, 120 + ((i * 53) % 200), 12);
  g.fillStyle = "#8CCBEA";
  g.fillRect(490, 120, 170, 120);
  g.fillStyle = "#16141A";
  g.fillRect(490, 260, 170, 40);
  return c.toDataURL("image/png");
}

(window as unknown as { __plutos: unknown }).__plutos = { set, calls, desktop: fakeDesktop, reset: () => ((state = base), calls.splice(0), listeners.forEach((f) => f())) };

render(
  <StoreContext.Provider value={store}>
    <Root />
  </StoreContext.Provider>,
  document.getElementById("root") as HTMLElement,
);
