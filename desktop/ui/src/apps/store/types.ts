// What the store's Rust module answers (desktop/apps/store). Every string is
// text to show as text, never markup; icons are `pikko://app/store/…` URLs the
// host serves from its local cache.
import type { AppCall } from "../../gen/apps/AppCall";

export type Source = "apt" | "snap" | "flatpak";

/** A listing's source: a real one, or an app already here. */
export type EntrySource = Source | "made" | "web";

export interface EntryView {
  source: EntrySource;
  source_label: string;
  id: string;
  name: string;
  summary: string;
  icon: string;
  verified: boolean;
  /** Empty when the size isn't known. */
  size_text: string;
}

/** One result: the best-maintained source, and the same app elsewhere. */
export interface RowView {
  default: EntryView;
  others: EntryView[];
}

/** Which sources could not be reached, with the words to show. */
export interface Reach {
  offline: boolean;
  snap_down: boolean;
  failed: string[];
  offline_line: string | null;
  snap_line: string | null;
}

export interface SearchReply extends Reach {
  rows: RowView[];
  /** Set when every source failed; made apps and websites still answered. */
  message?: string;
}

export interface PermissionView {
  words: string;
  level: "strong" | "notice" | "info";
}

/** One of the questions every app is asked (board: PvAppStore), answered. */
export interface AnswerView {
  what: string;
  answer: string;
  level: "strong" | "notice" | "info";
}

export interface DetailView {
  source: Source;
  source_label: string;
  id: string;
  name: string;
  download_text: string;
  installed_text: string;
  /** Strong first. */
  permissions: PermissionView[];
  /** The same questions for every app, answered; shown in place of the
   * lines when there are any. Empty (or absent, from an older host) when the
   * source doesn't say enough. */
  answers?: AnswerView[];
  needs_snap_service: boolean;
  steps: string[];
}

export interface InstalledApp {
  source: Source;
  source_label: string;
  id: string;
  name: string;
  icon: string;
}

export interface WebAppView {
  id: string;
  name: string;
  site: string;
}

/** A ready-made web app: a well-known website Plutos has an app for. */
export interface ReadyAppView {
  /** Its app id, which also names its icon. */
  id: string;
  name: string;
  /** Where it opens, and the same as people write it. */
  site: string;
  shown_site: string;
  /** Who runs the website. */
  owner: string;
  /** In the launcher (false once the person removed it). */
  here: boolean;
}

/** The Websites section's two lists. */
export interface WebReply {
  web_apps: WebAppView[];
  ready_apps: ReadyAppView[];
}

export interface InstalledReply extends WebReply {
  apps: InstalledApp[];
  failed: string[];
}

export interface MadeAppView {
  id: string;
  name: string;
}

/** The reply to an install or remove: the question is now on the dock. */
export interface AskReply {
  state: "waiting" | "done";
  message: string;
}

/** How an approval ended (the host's `settled` event). */
export interface Settled {
  action: "install" | "remove" | "remove_made";
  source: Source | null;
  id: string;
  how: "approved" | "declined" | "expired" | "failed";
  message: string;
  installed?: InstalledReply;
  made?: { apps: MadeAppView[] };
}

export type Tab = "discover" | "installed" | "made" | "websites";

/** What a page asks to be done with an app (install, remove, remove a made app). */
export type Ask = (key: string, call: AppCall) => Promise<void>;

/** The one question that may be waiting on the dock. */
export interface Pending {
  key: string;
  /** True once the host has put the question on the dock. */
  waiting: boolean;
}

export const WAITING_WORDS = "Waiting for your OK in the dock";

export const sourceKey = (source: string, id: string): string => `${source}:${id}`;
