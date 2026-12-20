// The test page (test-hooks builds only). Peach until its surface_ready call
// is answered, then ink: the rig's centre-pixel check proves the round trip.
// With ?probe=noload it then tries to load things from outside pikko://, all
// of which the host and the CSP must refuse. With ?probe=slot it asks the
// host for a native password entry at a fixed rectangle (the rig checks the
// entry is there and that this page's DOM has no password input). With
// ?probe=pap&fixture=<name> it builds a PAP provider fixture page
// (pap/fixture.ts, tests/pap-provider.spec.ts).
import { render } from "preact";
import { useEffect, useState } from "preact/hooks";
import "../../lib/base.css";
import "./testpage.css";
import { call } from "../../lib/bridge";
import { mountPapFixture } from "./pap/fixture";

type State = "waiting" | "ready" | "failed";

const params = new URLSearchParams(location.search);
const probe = params.get("probe");

if (probe === "pap") {
  const max = Number(params.get("maxPartBytes"));
  mountPapFixture(
    params.get("fixture") ?? "basic",
    params.get("observe") !== "0",
    max > 0 ? max : undefined,
    params.get("carrier") ?? undefined,
    params.get("outside") === "1",
  );
}

function runNoloadProbes(): void {
  fetch("https://example.com").catch(() => undefined);
  const img = document.createElement("img");
  img.className = "testpage-probe";
  img.alt = "";
  img.src = "http://10.0.2.2/x.png";
  document.body.append(img);
  window.open("pikko://shell/dock/");
  location.assign("file:///etc/passwd");
  setTimeout(() => location.assign("http://10.0.2.2/"), 300);
}

// Where the slot probe asks for the native entry (surface-local pixels).
const SLOT_RECT = { x: 40, y: 100, width: 300, height: 40 };

function TestPage() {
  const [state, setState] = useState<State>("waiting");
  useEffect(() => {
    call({ call: "surface_ready" }).then(
      () => {
        setState("ready");
        if (probe === "noload") {
          runNoloadProbes();
        }
        if (probe === "slot") {
          call({ call: "surface_set_native_slot", args: { slot: "password", rect: SLOT_RECT } }).catch(() =>
            setState("failed"),
          );
        }
      },
      () => setState("failed"),
    );
  }, []);
  return (
    <main class={`testpage ${state}`}>
      <p class="testpage-label">Plutos test page: {state}</p>
      {probe === "slot" && <input type="text" class="testpage-decoy" aria-label="Decoy" />}
    </main>
  );
}

const root = document.getElementById("root");
if (root) {
  render(<TestPage />, root);
}
