// Zip files in Files: what is inside one, for the side panel, and the lines
// above Ask Files: the question about a zip that grows huge, how far a job is,
// and what came of it. The host reads and writes the zips and decides what may
// come out of one and where that goes; this only draws what it says. The names
// are from inside somebody's zip, so they are text nodes only.
//
// A person takes the files out: with a double-click, Enter, a button or the
// menu. Opening a zip never does. Making one is the page's (index.tsx); its
// job has a line here like any other. The agent may read all of this and press
// none of it (data-pap-see-only).
import type { RefObject } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import type { Entry } from "../../gen/apps/Entry";
import type { ExtractReply } from "../../gen/apps/ExtractReply";
import type { FilesDone } from "../../gen/apps/FilesDone";
import type { JobEnd } from "../../gen/apps/JobEnd";
import type { JobsView } from "../../gen/apps/JobsView";
import type { JobView } from "../../gen/apps/JobView";
import type { ZipView } from "../../gen/apps/ZipView";
import { appCall, onHostEvent } from "../../lib/appbridge";
import { Button } from "../../lib/components/Button";
import { fmtSize, words } from "./words";

/** Where the files go: beside the zip, or into a folder the person picks. */
export type To = "beside" | "pick";

/** A zip that someone only passes by isn't looked at. */
const PAUSE_MS = 250;
/** A look that takes longer says that it is looking. */
const SLOW_MS = 600;
/** How long a result stays. */
const RESULT_MS = 10_000;

const count = (n: number, what: string): string => `${n} ${what}${n === 1 ? "" : "s"}`;

// ---- the side panel ----------------------------------------------------------

type Inside = { kind: "looking" } | { kind: "zip"; zip: ZipView } | { kind: "problem"; message: string };

/** What is inside the zip `token` names, and the buttons that take it out.
 * `into`: what the place its files go to is called, for a zip in a place Files
 * can't show. Give it the token as its key: it is about one zip. */
export function ZipPanel({ token, into, onExtract }: { token: string; into: string | null; onExtract: (to: To) => void }) {
  const [inside, setInside] = useState<Inside | null>(null);

  useEffect(() => {
    let timer = 0;
    let looking = false;
    let gone = false;
    const look = async () => {
      looking = true;
      timer = window.setTimeout(() => setInside({ kind: "looking" }), SLOW_MS);
      let found: Inside;
      try {
        found = { kind: "zip", zip: (await appCall({ call: "files_zip_look", args: { token } })) as ZipView };
      } catch (e) {
        found = { kind: "problem", message: words(e) };
      }
      looking = false;
      if (gone) return;
      window.clearTimeout(timer);
      setInside(found);
    };
    timer = window.setTimeout(() => void look(), PAUSE_MS);
    return () => {
      gone = true;
      window.clearTimeout(timer);
      if (looking) void appCall({ call: "files_zip_look_stop" }).catch(() => undefined);
    };
  }, [token]);

  if (inside === null) return null;
  if (inside.kind === "looking") return <p class="soft">Looking inside…</p>;
  if (inside.kind === "problem") return <p class="soft">{inside.message}</p>;
  const { files, folders, size, names } = inside.zip;
  const more = (files > 0 ? files : folders) - names.length;
  // The second click of a double-click is no second press.
  const press = (to: To) => (e: MouseEvent) => {
    if (e.detail < 2) onExtract(to);
  };
  return (
    <>
      <p class="soft">{files > 0 ? `${count(files, "file")}, ${fmtSize(size)}` : count(folders, "folder")}</p>
      <ul class="z-names" aria-label="Inside">
        {names.map((n, i) => (
          <li key={i} title={n}>
            {n}
          </li>
        ))}
        {more > 0 && <li>and {more} more</li>}
      </ul>
      <div class="z-do" data-pap-key="files.zip" data-pap-see-only="">
        <Button primary onClick={press("beside")}>
          {into === null ? "Extract" : `Extract to ${into}`}
        </Button>
        <Button onClick={press("pick")}>Extract to…</Button>
      </div>
    </>
  );
}

// ---- the lines above Ask Files --------------------------------------------------

/** What the rest of Files asks of the lines. */
export interface Zips {
  /** Takes the files out of a zip: for what a person does, and nothing else. */
  extract(token: string, to: To): void;
  /** Asks the host how its jobs are. */
  load(): Promise<void>;
  /** "Don't extract", when that is being asked. */
  dismiss(): boolean;
  /** What had the token `from` is `to` now. */
  renamed(from: string, to: Entry): void;
}

interface LinesProps {
  zips: RefObject<Zips | null>;
  /** Why something can't be done, in the host's words. */
  onFail(e: unknown): void;
  /** A button that had the keyboard is gone. */
  focusList(): void;
  /** The files of this zip are being taken out. */
  onStarted(token: string): void;
  /** A job is over. `last`: no other one runs or waits. */
  onEnded(end: JobEnd, last: boolean): void;
  /** Shows what `end` made. */
  onOpen(end: JobEnd): void;
  /** When a new name that someone just gave is there, or was refused. */
  named(): Promise<unknown>;
  /** What `end` made is in the Bin again. */
  onUndone(end: JobEnd, done: FilesDone): void;
}

/** The lines have their own state: how far a job is changes five times a
 * second, and the list isn't drawn again for that. */
export function ZipLines({ zips, onFail, focusList, onStarted, onEnded, onOpen, named, onUndone }: LinesProps) {
  const [question, setQuestion] = useState<{ token: string; to: To; message: string } | null>(null);
  const [jobs, setJobs] = useState<JobView[]>([]);
  const [ended, setEnded] = useState<JobEnd[]>([]);
  const asking = useRef(false);
  const news = useRef(false);

  const extract = async (token: string, to: To, anyway = false) => {
    setQuestion(null);
    try {
      const call = to === "beside" ? "files_zip_extract" : "files_zip_extract_to";
      const r = (await appCall({ call, args: { token, anyway } })) as ExtractReply;
      if (r.kind === "ask") setQuestion({ token, to, message: r.message });
      else if (r.kind === "started") onStarted(token);
    } catch (e) {
      onFail(e);
    }
  };

  const load = async () => {
    news.current = true;
    if (asking.current) return;
    asking.current = true;
    while (news.current) {
      news.current = false;
      try {
        const now = (await appCall({ call: "files_jobs" })) as JobsView;
        setJobs(now.jobs);
        setEnded((all) => [...all, ...now.ended]);
        now.ended.forEach((end, i) => onEnded(end, now.jobs.length === 0 && i === now.ended.length - 1));
      } catch (e) {
        console.log(`files: files_jobs failed: ${words(e)}`);
      }
    }
    asking.current = false;
  };

  const dismiss = () => {
    if (question === null) return false;
    setQuestion(null);
    focusList();
    return true;
  };

  /** The result of a job stays about what the job made. */
  const renamed = (from: string, to: Entry) => setEnded((all) => all.map((x) => (x.made?.token === from ? { ...x, made: to } : x)));

  zips.current = { extract: (token, to) => void extract(token, to), load, dismiss, renamed };
  useEffect(
    () =>
      onHostEvent((e) => {
        if ((e as { event?: unknown } | null)?.event === "files_jobs") void zips.current?.load();
      }),
    [],
  );

  const drop = (end: JobEnd) => setEnded((all) => all.filter((x) => x.job !== end.job));
  const undo = async (end: JobEnd) => {
    drop(end);
    // If its name was being changed, that is done now.
    focusList();
    await named();
    try {
      onUndone(end, (await appCall({ call: "files_job_undo", args: { job: end.job } })) as FilesDone);
    } catch (e) {
      onFail(e);
    }
  };
  const cancel = (job: number) => {
    focusList();
    void appCall({ call: "files_job_cancel", args: { job } }).catch(onFail);
  };

  if (question === null && jobs.length === 0 && ended.length === 0) return null;
  return (
    <section class="lines" aria-label="Zip files" data-pap-key="files.jobs" data-pap-see-only="">
      {question !== null && (
        <Question
          key={question.token}
          message={question.message}
          onNo={dismiss}
          onYes={() => {
            void extract(question.token, question.to, true);
            focusList();
          }}
        />
      )}
      {ended.map((e) => (
        <Result key={e.job} end={e} onOpen={onOpen} onUndo={(x) => void undo(x)} onOver={drop} />
      ))}
      {jobs.map((j) => (
        <Job key={j.job} job={j} onCancel={cancel} />
      ))}
    </section>
  );
}

/** "This 2 MB zip holds 40 GB. Extract it anyway?" */
function Question({ message, onNo, onYes }: { message: string; onNo: () => void; onYes: () => void }) {
  const no = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    // Not out of a field that someone is typing in.
    if (!(document.activeElement instanceof HTMLInputElement)) no.current?.focus();
  }, []);
  return (
    <div class="line" role="alertdialog" aria-labelledby="zip-question">
      <span class="l-text" id="zip-question">
        {message}
      </span>
      <div class="l-do">
        <Button primary btnRef={no} onClick={onNo}>
          Don't extract
        </Button>
        <Button onClick={onYes}>Extract anyway</Button>
      </div>
    </div>
  );
}

function Job({ job, onCancel }: { job: JobView; onCancel: (job: number) => void }) {
  const { state, title, files, of, percent } = job;
  const counted = of > 0 ? `${files} of ${count(of, "file")}` : "Getting ready…";
  const far = state === "waiting" ? "Waiting its turn" : state === "stopping" ? "Stopping…" : counted;
  return (
    <div class="line" role="group" aria-label={title}>
      <span class="l-title" role="status" title={title}>
        {title}
      </span>
      <span class="l-far">{far}</span>
      {state !== "stopping" && (
        <button type="button" class="tool" onClick={() => onCancel(job.job)}>
          Cancel
        </button>
      )}
      {state !== "waiting" && (
        <div class="l-bar" role="progressbar" aria-label={title} aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent}>
          <div style={{ translate: `${percent - 100}% 0` }} />
        </div>
      )}
    </div>
  );
}

/** What came of a job. It goes after a while, which begins when someone can see
 * it: a long job is often done behind another window. */
function Result({ end, onOpen, onUndo, onOver }: { end: JobEnd; onOpen: (end: JobEnd) => void; onUndo: (end: JobEnd) => void; onOver: (end: JobEnd) => void }) {
  useEffect(() => {
    let timer = 0;
    const seen = () => {
      timer = window.setTimeout(() => onOver(end), RESULT_MS);
    };
    if (document.hasFocus()) seen();
    else window.addEventListener("focus", seen, { once: true });
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("focus", seen);
    };
  }, []);
  const { made } = end;
  return (
    <div class="line" role="group" aria-label={end.message}>
      {made !== null && <span class="l-dot" aria-hidden="true" />}
      <span class="l-text" role="status">
        {end.message}
      </span>
      <div class="l-do">
        {made !== null && (
          <button type="button" class="tool next" onClick={() => onOpen(end)}>
            Open
          </button>
        )}
        {end.undoable && (
          <button type="button" class="tool" onClick={() => onUndo(end)}>
            Undo
          </button>
        )}
      </div>
    </div>
  );
}
