// The bar's words and rules, apart from how they are drawn: which jobs show,
// what a row is, the sentences for nothing found, and when the typed words
// are kept.
import type { Folder } from "../../gen/mac/Folder";
import type { PageFile } from "../../gen/mac/PageFile";
import type { PageState } from "../../gen/mac/PageState";
import type { Where } from "../../gen/mac/Where";

/** How long the words stay after the bar closed with nothing running (Review
 * Focus 2: a macOS dialog that takes the keyboard closes the bar). */
export const KEEP_MS = 60_000;

export const PLACEHOLDER = "What do you need?";
export const PLACEHOLDER_FIND = "Type a file name";
export const PLACEHOLDER_WRITE = "What should I write?";
export const LOOKING = "Looking through your folders…";

export type Job = "tidy" | "write" | "find";

/** A job offered in the empty bar, chosen with its letter while the field is empty. */
export interface JobRow {
  job: Job;
  letter: "T" | "W" | "F";
  label: string;
  /** The tile's colour: the job's own. */
  tone: "haze" | "coral" | "plain";
  /** The agentd feature it needs; finding needs only the app itself. */
  feature: string;
}

export const JOBS: JobRow[] = [
  { job: "tidy", letter: "T", label: "Tidy my Downloads folder", tone: "haze", feature: "app_tidy" },
  { job: "write", letter: "W", label: "Write a document", tone: "coral", feature: "app_write" },
  { job: "find", letter: "F", label: "Find a file", tone: "plain", feature: "app" },
];

/** What the bar is asking for: anything, or the words of a chosen job. */
export type Mode = "any" | "find" | "write";

/** One row of the list. */
export type Row =
  | { kind: "job"; key: string; job: JobRow }
  | { kind: "file"; key: string; file: PageFile }
  | { kind: "ask"; key: string; text: string; place: Where }
  | { kind: "write"; key: string; text: string; place: Where | null };

export const ALL_FOLDERS: Folder[] = ["downloads", "documents", "desktop"];

const FOLDER_NAMES: Record<Folder, string> = {
  downloads: "Downloads",
  documents: "Documents",
  desktop: "Desktop",
};

export function folderName(f: Folder): string {
  return FOLDER_NAMES[f];
}

/** The folders Plutos may look in. Never chosen means the app is about to
 * allow all three (until the first-run screen, Task 18). */
export function allowed(state: PageState | null): Folder[] {
  return state?.folders ?? ALL_FOLDERS;
}

export function has(state: PageState | null, feature: string): boolean {
  return state?.features.includes(feature) ?? false;
}

/** The jobs to offer: those agentd can do, and tidying only with Downloads allowed. */
export function jobsFor(state: PageState | null): JobRow[] {
  return JOBS.filter((j) => has(state, j.feature) && (j.job !== "tidy" || allowed(state).includes("downloads")));
}

/** "Downloads", "Downloads or Desktop", "Downloads, Documents or Desktop". */
export function orList(names: string[]): string {
  if (names.length <= 1) return names[0] ?? "";
  return `${names.slice(0, -1).join(", ")} or ${names[names.length - 1]}`;
}

/** Nothing found, naming only the folders that were looked in. */
export function nothingFound(looked: Folder[]): string {
  if (looked.length === 0) return "Plutos may not look in any folder.";
  return `No file with that name in ${orList(looked.map(folderName))}.`;
}

export function refusedWords(f: Folder): string {
  return `macOS won't let Plutos see your ${folderName(f)} folder.`;
}

export function fileCount(n: number): string {
  return n === 1 ? "1 file" : `${n} files`;
}

export const PLACE_WORDS: Record<Where, string> = {
  device: "on this Mac",
  cloud: "cloud",
};

/** Marks that turn text around (U+202A–202E, U+2066–2069). In a file name
 * they are shown, not obeyed: "invoice<RLO>fdp.exe" must not pass for a PDF. */
const TURNING = /[\u202A-\u202E\u2066-\u2069]/g;

/** `text` with each turning mark shown as U+FFFD. Joiners (U+200C, U+200D)
 * and plain direction marks stay. */
export function visible(text: string): string {
  return text.replace(TURNING, "\uFFFD");
}

/** The tile's letter: the first letter or digit of the extension, else of
 * the name ("D" for a .docx, "P" for a .pdf). */
export function tileLetter(name: string): string {
  const dot = name.lastIndexOf(".");
  const ext = dot > 0 ? name.slice(dot + 1) : "";
  const first = (s: string) => /[\p{L}\p{N}]/u.exec(s)?.[0];
  return (first(ext) ?? first(name) ?? "·").toUpperCase();
}

/** Whether the words typed before the bar closed are still wanted when it
 * opens again: within a minute, or however long while something runs. */
export function keepWords(leftAt: number | null, now: number, running: boolean): boolean {
  return leftAt === null || running || now - leftAt <= KEEP_MS;
}
