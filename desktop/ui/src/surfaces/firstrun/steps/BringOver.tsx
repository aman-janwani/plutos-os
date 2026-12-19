// "Bring things over": looks for a bundle the Plutos assistant made on
// Windows and copies it into the home folder. The host opens drives
// read-only to look; nothing on them changes. The copy carries on in the
// background, so Continue works at any time.
//
// Looking first never asks for a password, so only USB drives open. When a
// drive inside the computer is locked (often the Windows drive, where the
// assistant may have saved the bundle), "Look on this computer's drives"
// lets the system ask for the password. Every word from the host is shown as
// a text node.
import { call } from "../../../lib/bridge";
import type { BundleChoice } from "../../../gen/BundleChoice";
import type { StepProps } from "./types";

export const BRING_OVER_TITLE = "Bring things over";

const INTRO =
  "If you used the Plutos assistant on Windows, your files and photos are in a bundle on a drive. Plug it in and Plutos copies them into your home folder. Nothing on the drive is changed.";
const LATER = "You can also skip this. Your bundle stays on the drive.";

function look(run: StepProps["run"], ask: boolean) {
  run(call({ call: "first_run_import_find", args: { ask } }));
}

function Bundle({ b, run }: { b: BundleChoice; run: StepProps["run"] }) {
  const who = b.windows_user ? `${b.windows_user}'s files` : "Files";
  const where = b.drive ? ` on ${b.drive}` : "";
  const when = b.made ? `, saved ${b.made}` : "";
  return (
    <li class="bundle" data-part="bundle">
      <span class="bundle-name">{`${who}${where}${when}`}</span>
      <button
        type="button"
        class="btn go"
        data-part="bring"
        onClick={() => run(call({ call: "first_run_import_start", args: { token: b.token } }))}
      >
        Bring it over
      </button>
    </li>
  );
}

export function BringOver({ view, run }: StepProps) {
  const b = view.bring;
  const words = b.words ? (
    <p class="body" data-part="bring-words" role="status">
      {b.words}
    </p>
  ) : null;

  if (b.state === "looking") {
    return (
      <p class="body" data-part="bring-looking" role="status">
        Looking on your drives…
      </p>
    );
  }

  if (b.state === "copying" || b.state === "done" || b.state === "stopped") {
    const total = Math.max(b.total_files, b.done_files);
    return (
      <>
        {b.state === "copying" && (
          <>
            <progress
              class="bring-progress"
              data-part="bring-progress"
              max={total || 1}
              value={b.done_files}
              aria-label="Copying your files"
            />
            <p class="body" data-part="bring-count" role="status">
              {total ? `${b.done_files} of ${total} files copied. You can carry on: the copy goes on by itself.` : "Starting the copy…"}
            </p>
          </>
        )}
        {b.state !== "copying" && (
          <p class="body" data-part="bring-count">
            {`${b.done_files} files copied.`}
            {b.renamed ? ` ${b.renamed} kept beside a file of the same name.` : ""}
            {b.left_out ? ` ${b.left_out} left out; the originals are still on Windows.` : ""}
          </p>
        )}
        {words}
        {b.state === "stopped" && (
          <button type="button" class="btn" data-part="look" onClick={() => look(run, false)}>
            Look again
          </button>
        )}
      </>
    );
  }

  if (b.state === "found") {
    return (
      <>
        {b.bundles.length > 0 && (
          <ul class="bundles" data-part="bundles">
            {b.bundles.map((x) => (
              <Bundle key={x.token} b={x} run={run} />
            ))}
          </ul>
        )}
        {words}
        {b.locked > 0 && (
          <p class="body" data-part="locked">
            {b.locked === 1
              ? "One drive in this computer needs your password before Plutos can look on it. If you saved the bundle on Windows' own drive, it is there."
              : `${b.locked} drives in this computer need your password before Plutos can look on them. If you saved the bundle on Windows' own drive, it is there.`}
          </p>
        )}
        <div class="key-row">
          {b.locked > 0 && (
            <button type="button" class="btn" data-part="look-asking" onClick={() => look(run, true)}>
              Look on this computer's drives
            </button>
          )}
          <button type="button" class="btn" data-part="look" onClick={() => look(run, false)}>
            Look again
          </button>
        </div>
      </>
    );
  }

  return (
    <>
      <p class="body" data-part="bring-over-note">
        {INTRO}
      </p>
      <button type="button" class="btn go" data-part="look" onClick={() => look(run, false)}>
        Look for my files
      </button>
      <p class="body" data-part="bring-later">
        {LATER}
      </p>
    </>
  );
}
