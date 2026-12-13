import { createContext } from "preact";
import { useContext, useEffect, useState } from "preact/hooks";
import type { App, AppState } from "../state/app";

/** What the screens need from the app: its state and its actions. */
export interface Store {
  get(): AppState;
  subscribe(f: () => void): () => void;
  actions: Pick<
    App,
    | "setTab"
    | "sendTask"
    | "stopTask"
    | "answer"
    | "refreshScreen"
    | "startPairing"
    | "cancelPairing"
    | "retryPairing"
    | "dismissPairFailure"
    | "forget"
    | "setPhoneName"
    | "usePastedLink"
    | "wake"
    | "enablePush"
  >;
}

export const StoreContext = createContext<Store | null>(null);

export function useStore(): Store {
  const s = useContext(StoreContext);
  if (!s) throw new Error("No store");
  return s;
}

export function useAppState(): AppState {
  const store = useStore();
  const [s, setS] = useState(store.get());
  useEffect(() => {
    setS(store.get());
    return store.subscribe(() => setS(store.get()));
  }, [store]);
  return s;
}

/** A clock that ticks every `ms`, for "12 seconds ago" and the question timers. */
export function useNow(ms = 1000, now: () => number = Date.now): number {
  const [t, setT] = useState(now());
  useEffect(() => {
    const id = setInterval(() => setT(now()), ms);
    return () => clearInterval(id);
  }, [ms, now]);
  return t;
}

export function appStore(app: App): Store {
  return {
    get: app.get,
    subscribe: app.subscribe,
    actions: {
      setTab: (t) => app.setTab(t),
      sendTask: (t, m) => app.sendTask(t, m),
      stopTask: () => app.stopTask(),
      answer: (id, yes) => app.answer(id, yes),
      refreshScreen: (q) => app.refreshScreen(q),
      startPairing: () => app.startPairing(),
      cancelPairing: () => app.cancelPairing(),
      retryPairing: () => app.retryPairing(),
      dismissPairFailure: () => app.dismissPairFailure(),
      forget: () => app.forget(),
      setPhoneName: (n) => app.setPhoneName(n),
      usePastedLink: (t) => app.usePastedLink(t),
      wake: () => app.wake(),
      enablePush: () => app.enablePush(),
    },
  };
}
