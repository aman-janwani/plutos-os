// The known-sites bar (Task 45j). On a site the shipped list says needs
// DRM or calls, the chrome offers Firefox. The button takes the same path as
// the menu item and the refusal screen's button: the host hands Firefox the
// page's address and nothing else. When it can't ("Firefox isn't
// installed."), the host's words show under the button.
import { useState } from "preact/hooks";
import { Button } from "../../lib/components/Button";

/** What the site needs (the host's `pikko_browser_core::handoff::Needs`).
 * The generated type replaces this once the browser's state carries it
 * (Task 45b's `browser_state`). */
export type Needs = "drm" | "calls" | "sign_in";

export const BAR_TEXT = "This site needs features Plutos Browser doesn't have yet. Open in Firefox?";
export const OPEN_IN_FIREFOX = "Open in Firefox";

/** When Google refuses the sign-in in a web app's window. */
export const signInText = (app: string) => `Google didn't accept the sign-in here. You can use ${app} in Firefox instead.`;

interface Props {
  /** The front tab's entry in the known-sites list; no bar when null. */
  needs: Needs | null;
  /** What the bar says, when it isn't the known-sites words. */
  text?: string;
  /** Asks the host to open the front tab in Firefox (rejects with the
   * host's words). */
  onOpen(): Promise<unknown>;
}

export function CompatBar({ needs, text = BAR_TEXT, onOpen }: Props) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  if (!needs) return null;

  const open = () => {
    setBusy(true);
    setError(null);
    onOpen().then(
      () => setBusy(false),
      (e: unknown) => {
        setBusy(false);
        setError(e instanceof Error ? e.message : String(e));
      },
    );
  };

  return (
    <div class="br-compat" role="region" aria-label="Site compatibility" data-needs={needs}>
      <p class="br-compat-text">{text}</p>
      <Button primary busy={busy} onClick={open}>
        {OPEN_IN_FIREFOX}
      </Button>
      {error ? (
        <p class="br-compat-error" role="alert">
          {error}
        </p>
      ) : null}
    </div>
  );
}
