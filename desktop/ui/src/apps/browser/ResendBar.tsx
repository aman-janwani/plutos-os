// "Send the form again?" A tab would send a form a second time (going back
// to a page a form made, or a reopened tab). Nothing is sent until the
// person answers; "Don't send" is the default.
import { useEffect, useRef } from "preact/hooks";
import type { BrowserResendAsk } from "../../gen/apps/BrowserResendAsk";
import { appCall } from "../../lib/appbridge";
import { Button } from "../../lib/components/Button";

export function ResendBar({ ask, onDone }: { ask: BrowserResendAsk; onDone: () => void }) {
  const keep = useRef<HTMLButtonElement>(null);
  useEffect(() => keep.current?.focus(), [ask]);
  const answer = (send: boolean) => {
    onDone();
    appCall({ call: "browser_resend", args: { send } }).catch((e: unknown) =>
      console.log(`browser: browser_resend failed: ${e instanceof Error ? e.message : String(e)}`),
    );
  };
  const question = `Send the form on ${ask.site || "this page"} again?`;
  return (
    <div class="browser-resend" role="alertdialog" aria-label={question} aria-describedby="browser-resend-why">
      <span>
        <strong>{question}</strong>{" "}
        <span id="browser-resend-why">
          This page was made by sending a form. Sending it again could repeat a payment or a message.
        </span>
      </span>
      <span class="browser-resend-actions">
        <Button onClick={() => answer(true)}>Send again</Button>
        <Button primary btnRef={keep} onClick={() => answer(false)}>
          Don't send
        </Button>
      </span>
    </div>
  );
}
