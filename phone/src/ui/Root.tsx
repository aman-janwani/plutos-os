import { useEffect } from "preact/hooks";
import { Invite, PairFailed, Pairing, Removed, Welcome } from "./Boot";
import { useAppState, useStore } from "./hooks";
import { Main } from "./Main";

export function Root() {
  const s = useAppState();
  const { actions } = useStore();
  useEffect(() => {
    const wake = () => document.visibilityState !== "hidden" && actions.wake();
    document.addEventListener("visibilitychange", wake);
    window.addEventListener("online", wake);
    window.addEventListener("offline", wake);
    return () => {
      document.removeEventListener("visibilitychange", wake);
      window.removeEventListener("online", wake);
      window.removeEventListener("offline", wake);
    };
  }, [actions]);
  const b = s.boot;
  switch (b.name) {
    case "loading":
      return <main class="boot" aria-busy="true" aria-label="Loading" />;
    case "welcome":
      return <Welcome problem={b.problem} />;
    case "invite":
      return <Invite replaces={b.replaces} />;
    case "pairing":
      return <Pairing {...b} />;
    case "pair-failed":
      return <PairFailed reason={b.reason} again={b.again} />;
    case "main":
      return s.conn === "removed" ? <Removed /> : <Main />;
  }
}
