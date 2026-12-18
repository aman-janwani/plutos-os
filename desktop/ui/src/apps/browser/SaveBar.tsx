// The save bar (Task 45i, D1): "Save sign-in for <site>?" with "Save" and "Not now", shown after
// a person submits a sign-in form. It names the site only: the user name and the password stay
// in the browser process and go straight to the keyring on "Save". Its root carries
// data-pap-omit, so the chrome's tree never shows it to the assistant, which can't save a sign-in.

export interface SaveBarProps {
  /** The exact origin, `https://host[:port]`, from the browser's own view, never from the page. */
  site: string;
  /** The person's answer: true for "Save", false for "Not now". */
  onAnswer: (save: boolean) => void;
}

export function SaveBar({ site, onAnswer }: SaveBarProps) {
  return (
    <div class="save-bar" data-pap-omit="" role="region" aria-label="Save sign-in">
      <p class="save-bar-text">Save sign-in for {site}?</p>
      <button type="button" class="save-bar-save" onClick={() => onAnswer(true)}>
        Save
      </button>
      <button type="button" class="save-bar-later" onClick={() => onAnswer(false)}>
        Not now
      </button>
    </div>
  );
}
