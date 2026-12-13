import type { ComponentChildren } from "preact";
import { useState } from "preact/hooks";
import { Mark, IconWarn } from "./icons";
import { useAppState, useStore } from "./hooks";
import type { Boot } from "../state/app";

function Page(props: { children: ComponentChildren; label: string }) {
  return (
    <main class="boot" aria-label={props.label}>
      {props.children}
    </main>
  );
}

const PROBLEMS: Record<string, string> = {
  unreadable: "That link isn't a Plutos pairing link. Scan the QR again, or make a new one.",
  newer: "That link is from a newer version of Plutos. Update this app, then scan again.",
};

export function Welcome({ problem }: { problem?: string }) {
  const { actions } = useStore();
  const [paste, setPaste] = useState("");
  return (
    <Page label="Welcome">
      <div class="boot-mark">
        <Mark size={56} />
      </div>
      <h1 class="boot-title">Control your computer from here</h1>
      <p class="boot-lede">Send a task, answer a question, see the screen. Everything is sealed between this phone and your computer.</p>
      {problem && (
        <p class="notice notice-bad" role="alert">
          <IconWarn /> {PROBLEMS[problem] ?? PROBLEMS.unreadable}
        </p>
      )}
      <ol class="how">
        <li>On your computer, open Settings, then Control from your phone.</li>
        <li>Choose Pair another phone. A QR appears.</li>
        <li>Scan it with this phone's camera and open the link.</li>
      </ol>
      <form
        class="paste"
        onSubmit={(e) => {
          e.preventDefault();
          if (paste.trim()) actions.usePastedLink(paste);
        }}
      >
        <label for="paste">Or paste the link</label>
        <div class="row">
          <input id="paste" class="field" value={paste} onInput={(e) => setPaste((e.target as HTMLInputElement).value)} placeholder="https://…" autocomplete="off" autocapitalize="off" spellcheck={false} inputMode="url" />
          <button class="btn btn-quiet" type="submit" disabled={!paste.trim()}>
            Use link
          </button>
        </div>
      </form>
    </Page>
  );
}

export function Invite({ replaces }: { replaces?: string }) {
  const s = useAppState();
  const { actions } = useStore();
  return (
    <Page label="Pair with this computer">
      <div class="boot-mark">
        <Mark size={56} />
      </div>
      <h1 class="boot-title">Pair with this computer?</h1>
      <p class="boot-lede">Your computer will show a four-digit code. You check it matches, then choose Allow on the computer.</p>
      {replaces && (
        <p class="notice" role="note">
          This phone is paired with {replaces}. Pairing again replaces it.
        </p>
      )}
      <form
        class="stack"
        onSubmit={(e) => {
          e.preventDefault();
          void actions.startPairing();
        }}
      >
        <label for="phone-name">Name this phone</label>
        <input id="phone-name" class="field" value={s.phoneName} maxLength={40} onInput={(e) => actions.setPhoneName((e.target as HTMLInputElement).value)} autocomplete="off" />
        <p class="hint">Your computer shows this name when the phone asks for something.</p>
        <button class="btn btn-primary" type="submit" disabled={!s.phoneName.trim()}>
          Pair this phone
        </button>
        <button class="btn btn-quiet" type="button" onClick={() => actions.dismissPairFailure()}>
          Not now
        </button>
      </form>
    </Page>
  );
}

export function Pairing({ stage, code, computer }: Extract<Boot, { name: "pairing" }>) {
  const { actions } = useStore();
  if (stage === "connecting" || !code) {
    return (
      <Page label="Pairing">
        <div class="boot-mark">
          <Mark size={56} />
        </div>
        <h1 class="boot-title">Reaching your computer</h1>
        <p class="boot-lede" role="status">
          Setting up a private channel…
        </p>
        <button class="btn btn-quiet" type="button" onClick={() => actions.cancelPairing()}>
          Cancel
        </button>
      </Page>
    );
  }
  return (
    <Page label="Check the code">
      <h1 class="boot-title">Does {computer || "your computer"} show this code?</h1>
      <div class="code" role="img" aria-label={`Code ${code.split("").join(" ")}`}>
        <span class="code-ring" aria-hidden="true" />
        {code.split("").map((d, i) => (
          <span class="code-digit" key={i} aria-hidden="true">
            {d}
          </span>
        ))}
      </div>
      <p class="boot-lede" role="status">
        If it matches, choose Allow on the computer. If it doesn't, choose Deny, and don't pair.
      </p>
      <button class="btn btn-quiet" type="button" onClick={() => actions.cancelPairing()}>
        Cancel
      </button>
    </Page>
  );
}

export function PairFailed({ reason, again }: { reason: string; again: boolean }) {
  const { actions } = useStore();
  return (
    <Page label="Pairing didn't work">
      <h1 class="boot-title">Pairing didn't work</h1>
      <p class="notice notice-bad" role="alert">
        <IconWarn /> {reason}
      </p>
      {again && (
        <button class="btn btn-primary" type="button" onClick={() => actions.retryPairing()}>
          Try again
        </button>
      )}
      <button class="btn btn-quiet" type="button" onClick={() => actions.dismissPairFailure()}>
        Back
      </button>
    </Page>
  );
}

export function Removed() {
  const { actions } = useStore();
  const s = useAppState();
  return (
    <Page label="This phone was removed">
      <div class="boot-mark boot-mark-dim">
        <Mark size={56} />
      </div>
      <h1 class="boot-title">This phone was removed</h1>
      <p class="boot-lede">{s.computerName || "Your computer"} no longer lets this phone control it. Nothing from this phone will be answered.</p>
      <button class="btn btn-primary" type="button" onClick={() => void actions.forget()}>
        Pair again
      </button>
    </Page>
  );
}
