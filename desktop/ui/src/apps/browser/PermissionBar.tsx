// A site's question (Task 45d): "<site> wants to know your location." with "Allow", "Don't allow"
// and "Remember for this site" (not offered in a private window, nor for "This site wants to
// download …", a download nobody clicked). The host writes the question, from the tab's own address, never
// from anything the page says; the answer goes to the site that asked.
import { useState } from "preact/hooks";
import type { PermissionAsk } from "../../gen/apps/PermissionAsk";
import { appCall } from "../../lib/appbridge";
import "./tools.css";

export function PermissionBar({ ask }: { ask: PermissionAsk }) {
  const [remember, setRemember] = useState(false);
  const answer = (allow: boolean) =>
    appCall({ call: "browser_permission", args: { allow, remember: ask.can_remember && remember } })
      .then(() => setRemember(false))
      .catch(() => undefined);
  return (
    <div class="bt-bar bt-ask" role="alertdialog" aria-label="Site permission" aria-describedby="bt-ask-text">
      <p id="bt-ask-text" class="bt-ask-text" dir="auto">
        {ask.text}
      </p>
      {ask.can_remember ? (
        <label class="bt-check">
          <input type="checkbox" checked={remember} onChange={(e) => setRemember(e.currentTarget.checked)} />
          Remember for this site
        </label>
      ) : null}
      <button type="button" class="bt-key" onClick={() => answer(false)}>
        Don't allow
      </button>
      <button type="button" class="bt-key bt-primary" onClick={() => answer(true)}>
        Allow
      </button>
    </div>
  );
}
