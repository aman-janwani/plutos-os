// The bar (drawings 1 and 2): the field, the list under it, the footer, and
// the app's troubles in place of the list.
//
// Keys: the field keeps the keyboard. Up and Down choose a row (round at the
// ends), Return does it, Command+Return shows a file in Finder. While the
// field is empty, T, W and F choose a job; a letter that chose a job and is
// followed by more typing goes back into the field, so "where is…" keeps its
// "w". Esc closes, from anywhere (our own handler: the app's panel has none).
//
// Nothing is sent before Return except `search`, the words for finding files
// by name, which never leave the Mac. An answer to older words (a lower
// `seq`) is dropped. When the bar closes, the words stay for a minute, or as
// long as something runs: a macOS dialog that takes the keyboard closes the
// bar (Review Focus 2).
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import type { Folder } from "../../gen/mac/Folder";
import type { MacEvent } from "../../gen/mac/MacEvent";
import type { PageFile } from "../../gen/mac/PageFile";
import type { PageState } from "../../gen/mac/PageState";
import type { PageTrouble } from "../../gen/mac/PageTrouble";
import { LogoMark } from "../../lib/components/Logo";
import { Jobs, PlaceTag, Results, rowId } from "./Files";
import { listen, send } from "./host";
import { Refused, Trouble, troubleWords } from "./Problem";
import {
  allowed,
  fileCount,
  has,
  jobsFor,
  keepWords,
  LOOKING,
  nothingFound,
  PLACEHOLDER,
  PLACEHOLDER_FIND,
  PLACEHOLDER_WRITE,
  refusedWords,
  type Mode,
  type Row,
} from "./state";

interface Found {
  files: PageFile[];
  ready: boolean;
  refused: Folder[];
}

/** The folders that were looked in: allowed, and not refused. */
function lookedIn(state: PageState | null, refused: Folder[]): Folder[] {
  return allowed(state).filter((f) => !refused.includes(f));
}

/** What is said when an answer arrives. */
function foundWords(state: PageState | null, f: Found): string {
  const refused = f.refused.map(refusedWords).join(" ");
  if (f.files.length > 0) return refused === "" ? fileCount(f.files.length) : `${fileCount(f.files.length)}. ${refused}`;
  return foundMessage(state, f) ?? refused;
}

/** What the body shows when nothing was found: still looking, or nothing in
 * the folders looked in. When every allowed folder was refused, the refused
 * rows say it instead (null). */
function foundMessage(state: PageState | null, f: Found): string | null {
  if (!f.ready) return LOOKING;
  const looked = lookedIn(state, f.refused);
  if (looked.length === 0 && f.refused.length > 0) return null;
  return nothingFound(looked);
}

export function Bar() {
  const [state, setState] = useState<PageState | null>(null);
  const [trouble, setTrouble] = useState<PageTrouble | null>(null);
  const [text, setText] = useState("");
  const [mode, setMode] = useState<Mode>("any");
  const [found, setFound] = useState<Found | null>(null);
  const [sel, setSel] = useState(0);
  const [announce, setAnnounce] = useState("");
  const [note, setNote] = useState("");

  const fieldRef = useRef<HTMLInputElement>(null);
  const barRef = useRef<HTMLDivElement>(null);
  const firstButton = useRef<HTMLButtonElement | null>(null);
  /** The last search sent, and the one whose answer is wanted (null: none). */
  const seq = useRef(0);
  const wanted = useRef<number | null>(null);
  /** When the bar was last left (closed, or the keyboard went elsewhere). */
  const leftAt = useRef<number | null>(null);
  /** The opening whose first key hasn't arrived yet. */
  const keysFor = useRef<number | null>(null);
  /** A letter that chose a job, in case it was the start of a word. */
  const letter = useRef<string | null>(null);
  const stateRef = useRef<PageState | null>(null);
  stateRef.current = state;

  const focusField = () => fieldRef.current?.focus();

  const close = () => {
    leftAt.current = Date.now();
    send({ call: "close" });
  };

  /** A fresh bar: no words, no answer, no chosen job. */
  const reset = () => {
    wanted.current = null;
    letter.current = null;
    setText("");
    setMode("any");
    setFound(null);
    setSel(0);
    setNote("");
    setAnnounce("");
  };

  useEffect(() => {
    listen((e: MacEvent) => {
      switch (e.event) {
        case "opened":
          if (!keepWords(leftAt.current, Date.now(), stateRef.current?.running != null)) reset();
          leftAt.current = null;
          keysFor.current = e.opening;
          window.__pikkoMotion?.("enter");
          focusField();
          break;
        case "state":
          setState(e.state);
          setTrouble(null);
          break;
        case "found": {
          if (e.seq !== wanted.current) return;
          const f = { files: e.files, ready: e.ready, refused: e.refused };
          setFound(f);
          setSel(0);
          setAnnounce(foundWords(stateRef.current, f));
          break;
        }
        case "trouble":
          setTrouble(e.trouble);
          setAnnounce(troubleWords(e.trouble));
          break;
        case "note":
          setNote(e.text);
          setAnnounce(e.text);
          break;
        // Replies and History are drawn by the pages that come with Tasks 13 to 17.
        case "reply":
        case "history":
          break;
      }
    });
    const left = () => {
      leftAt.current = Date.now();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.isComposing) {
        e.preventDefault();
        close();
      }
    };
    window.addEventListener("blur", left);
    window.addEventListener("keydown", onKey, true);
    const hidden = () => {
      if (document.visibilityState === "hidden") left();
    };
    document.addEventListener("visibilitychange", hidden);
    send({ call: "ready" });
    return () => {
      window.removeEventListener("blur", left);
      window.removeEventListener("keydown", onKey, true);
      document.removeEventListener("visibilitychange", hidden);
    };
  }, []);

  // The trouble takes the keyboard to its first button; once agentd answers,
  // the field has it again.
  useEffect(() => {
    if (trouble) firstButton.current?.focus();
    else focusField();
  }, [trouble]);

  // The app sizes its panel to the bar.
  useLayoutEffect(() => {
    const bar = barRef.current;
    if (!bar) return;
    let last = -1;
    const tell = () => {
      const height = Math.ceil(bar.getBoundingClientRect().height);
      if (height !== last) {
        last = height;
        send({ call: "resize", height });
      }
    };
    const watch = new ResizeObserver(tell);
    watch.observe(bar);
    tell();
    return () => watch.disconnect();
  }, []);

  // ------------------------------------------------------------- rows

  const jobs = jobsFor(state);
  const typed = text.trim();
  const showingJobs = trouble === null && typed === "";
  let rows: Row[] = [];
  if (trouble !== null) {
    rows = [];
  } else if (typed === "") {
    rows = jobs.map((job) => ({ kind: "job", key: job.job, job }));
  } else if (mode === "write") {
    rows = [{ kind: "write", key: "write", text: typed, place: state?.write ?? null }];
  } else {
    rows = (found?.files ?? []).map((file) => ({ kind: "file", key: `f:${file.token}`, file }));
    if (has(state, "app_question") && state?.question) {
      rows.push({ kind: "ask", key: "ask", text: typed, place: state.question });
    }
  }
  const index = rows.length > 0 ? Math.min(sel, rows.length - 1) : -1;
  const current = index >= 0 ? rows[index] : undefined;

  useLayoutEffect(() => {
    if (index >= 0) document.getElementById(rowId(index))?.scrollIntoView({ block: "nearest" });
  }, [index, rows.length]);

  let message = "";
  if (!showingJobs && trouble === null && mode !== "write" && found && found.files.length === 0) {
    message = foundMessage(state, found) ?? "";
  }

  // ------------------------------------------------------------- doing

  const act = (row: Row | undefined, inFinder: boolean) => {
    if (!row) return;
    switch (row.kind) {
      case "job":
        if (row.job.job === "tidy") send({ call: "start", job: { job: "tidy", folder: "downloads" } });
        else setMode(row.job.job);
        break;
      case "file":
        send({ call: "open", token: row.file.token, in_finder: inFinder });
        break;
      case "ask":
        send({ call: "start", job: { job: "question", text: row.text, place: row.place } });
        break;
      case "write":
        // Without a place there is nothing to send yet: Task 17 shows why.
        if (row.place) send({ call: "start", job: { job: "write", text: row.text, place: row.place } });
        break;
    }
  };

  const onInput = (value: string) => {
    letter.current = null;
    setText(value);
    setSel(0);
    // Back to the jobs: their question comes back too. Only a truly empty
    // field: a space typed first in Write or Find stays in that job.
    if (value === "") setMode("any");
    if (mode === "write" || value.trim() === "") {
      wanted.current = null;
      setFound(null);
      return;
    }
    seq.current += 1;
    wanted.current = seq.current;
    send({ call: "search", seq: seq.current, query: value });
  };

  const onKeyDown = (e: KeyboardEvent) => {
    const input = fieldRef.current;
    if (e.isComposing) return;
    if (keysFor.current !== null) {
      send({ call: "keys_ready", opening: keysFor.current });
      keysFor.current = null;
    }
    const plain = !e.metaKey && !e.ctrlKey && !e.altKey;
    switch (e.key) {
      case "ArrowDown":
      case "ArrowUp": {
        letter.current = null;
        e.preventDefault();
        if (rows.length === 0) return;
        const step = e.key === "ArrowDown" ? 1 : -1;
        setSel((index + step + rows.length) % rows.length);
        return;
      }
      case "Enter":
        letter.current = null;
        e.preventDefault();
        act(current, e.metaKey);
        return;
      case "Backspace":
      case "Delete":
        // The letter is taken back: it won't return with the next key.
        letter.current = null;
        return;
    }
    if (!plain || e.key.length !== 1) return;
    // A second job letter right after one is a word ("two", "twitter"):
    // only the first letter of an empty field chooses.
    if (showingJobs && letter.current === null && input?.value === "") {
      const at = jobs.findIndex((j) => j.letter === e.key.toUpperCase());
      if (at >= 0) {
        e.preventDefault();
        letter.current = e.key;
        setSel(at);
        return;
      }
    }
    if (letter.current !== null && input) {
      // It was the start of a word: the letter goes back, and this key is
      // typed after it.
      input.value = letter.current;
      letter.current = null;
    }
  };

  // ------------------------------------------------------------- view

  const placeholder = mode === "write" ? PLACEHOLDER_WRITE : mode === "find" ? PLACEHOLDER_FIND : PLACEHOLDER;
  const listed = rows.length > 0;
  const searching = !showingJobs && trouble === null && mode !== "write";
  const listProps = {
    rows,
    index,
    onPick: (i: number, inFinder: boolean) => {
      setSel(i);
      act(rows[i], inFinder);
    },
    onHover: (i: number) => setSel(i),
  };

  return (
    <div class="bar" ref={barRef} role="dialog" aria-label="Plutos">
      <div class="head">
        <LogoMark size={22} class="mark" />
        <input
          id="field"
          ref={fieldRef}
          class="field"
          type="text"
          role="combobox"
          aria-label={PLACEHOLDER}
          aria-autocomplete="list"
          aria-controls={listed ? "rows" : undefined}
          aria-expanded={listed ? "true" : "false"}
          aria-activedescendant={current ? rowId(index) : undefined}
          autocomplete="off"
          spellcheck={false}
          dir="auto"
          placeholder={placeholder}
          value={text}
          onInput={(e) => onInput(e.currentTarget.value)}
          onKeyDown={onKeyDown}
        />
      </div>
      <div class="body">
        {trouble !== null ? (
          <Trouble
            trouble={trouble}
            firstRef={firstButton}
            onTryAgain={() => send({ call: "try_again" })}
            onStopHomebrew={() => send({ call: "stop_homebrew" })}
            onNotNow={close}
          />
        ) : showingJobs ? (
          listed && <Jobs {...listProps} />
        ) : (
          <>
            <Results {...listProps} message={message} />
            {mode !== "write" &&
              (found?.refused ?? []).map((f) => (
                <Refused
                  key={f}
                  folder={f}
                  onOpen={() => {
                    send({ call: "open_privacy" });
                    focusField();
                  }}
                />
              ))}
          </>
        )}
      </div>
      <div class="foot">
        {searching ? (
          <>
            <span class="foot-start">
              <PlaceTag place="device" />
              <span>File search never leaves your Mac</span>
            </span>
            <span class="foot-end">
              <span>↑↓ choose</span>
              {current?.kind === "file" && <span>⌘↩ show in Finder</span>}
            </span>
          </>
        ) : (
          <>
            <span class="foot-start">{note !== "" && showingJobs ? note : "Nothing is sent until you press Return"}</span>
            <span class="foot-end">esc to close</span>
          </>
        )}
      </div>
      <p class="sr" role="status">
        {announce}
      </p>
    </div>
  );
}
