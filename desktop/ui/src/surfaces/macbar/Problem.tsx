// When agentd isn't there for the app (won't start, the Homebrew one runs,
// another copy answers), and a folder macOS refused. The words are fixed
// (the plan's Copy for Task 6); "Save a report" comes with Task 19.
import type { Folder } from "../../gen/mac/Folder";
import type { PageTrouble } from "../../gen/mac/PageTrouble";
import { Button } from "../../lib/components/Button";
import { refusedWords } from "./state";

export const WONT_START = "Plutos couldn't start";
export const HOMEBREW =
  "The Homebrew version of the assistant is running. This app brings its own, and only one can run at a time. Your settings and history stay.";
export const ANOTHER_COPY = "Another copy of the assistant is running. Quit it, then try again.";

/** What is announced when the trouble shows. */
export function troubleWords(t: PageTrouble): string {
  switch (t) {
    case "wont_start":
      return WONT_START;
    case "homebrew":
      return HOMEBREW;
    case "another_copy":
      return ANOTHER_COPY;
  }
}

interface TroubleProps {
  trouble: PageTrouble;
  onTryAgain(): void;
  onStopHomebrew(): void;
  onNotNow(): void;
  /** The first button, which takes the keyboard when the trouble shows. */
  firstRef: { current: HTMLButtonElement | null };
}

export function Trouble({ trouble, onTryAgain, onStopHomebrew, onNotNow, firstRef }: TroubleProps) {
  return (
    <div class="trouble" data-trouble={trouble}>
      {trouble === "wont_start" && <h2 class="trouble-title">{WONT_START}</h2>}
      {trouble === "homebrew" && <p class="trouble-text">{HOMEBREW}</p>}
      {trouble === "another_copy" && <p class="trouble-text">{ANOTHER_COPY}</p>}
      <div class="buttons">
        {trouble === "homebrew" ? (
          <>
            <Button primary btnRef={firstRef} onClick={onStopHomebrew}>
              Stop the Homebrew one
            </Button>
            <Button onClick={onNotNow}>Not now</Button>
          </>
        ) : (
          <Button primary btnRef={firstRef} onClick={onTryAgain}>
            Try again
          </Button>
        )}
      </div>
    </div>
  );
}

/** A folder Plutos may use but macOS won't open, and the way to fix it. */
export function Refused({ folder, onOpen }: { folder: Folder; onOpen(): void }) {
  return (
    <div class="refused">
      <p class="refused-text">{refusedWords(folder)}</p>
      <Button class="small" onClick={onOpen}>
        Open System Settings
      </Button>
    </div>
  );
}
