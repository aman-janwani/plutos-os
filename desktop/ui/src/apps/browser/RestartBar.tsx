// The update bar (Task 45c, design 3.2): WebKitGTK was updated under the
// running browser. Restarting finishes it and brings the tabs back; the
// browser also restarts by itself once nobody is using it.
import { appCall } from "../../lib/appbridge";
import { Button } from "../../lib/components/Button";

export function RestartBar() {
  const restart = () => {
    appCall({ call: "browser_restart" }).catch((e: unknown) =>
      console.log(`browser: browser_restart failed: ${e instanceof Error ? e.message : String(e)}`),
    );
  };
  return (
    <div class="browser-restart" role="status">
      <span>Restart to finish an update</span>
      <Button primary onClick={restart}>
        Restart
      </Button>
    </div>
  );
}
