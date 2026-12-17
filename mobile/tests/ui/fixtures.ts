// Made-up app state for the screen tests, like #56's test page: the screens
// get a stand-in App whose actions only record that they were called.
import type { App, AppState } from "../../src/state/app";

export const T0 = new Date("2026-12-14T10:00:00Z").getTime();

export const base: AppState = {
  boot: { name: "main" },
  conn: "live",
  online: true,
  computerName: "Dell XPS",
  level: "view_and_approve",
  protocol: 1,
  tab: "tasks",
  tasks: [],
  questions: [],
  shot: { status: "none" },
  phoneName: "Pixel 8",
  pushEnabled: false,
  demo: false,
};

export const steps = [
  { n: 1, text: "Looking in Downloads", done: true },
  { n: 2, text: "Finding this month's bills", done: true },
  { n: 3, text: "Making a Bills folder", done: false },
];

/** The states #56's screen tests use, by the same names. */
export const states: Record<string, Partial<AppState>> = {
  welcome: { boot: { name: "welcome" } },
  "welcome-bad-link": { boot: { name: "welcome", problem: "unreadable" } },
  invite: { boot: { name: "invite" } },
  "invite-replaces": { boot: { name: "invite", replaces: "Dell XPS" } },
  "pairing-connecting": { boot: { name: "pairing", stage: "connecting" } },
  "pairing-code": { boot: { name: "pairing", stage: "code", code: "4821", computer: "Dell XPS" } },
  "pair-failed": {
    boot: {
      name: "pair-failed",
      reason: "The computer didn't answer. The QR may have expired (it lasts 5 minutes) or already been used. Make a new one in Plutos settings.",
      again: false,
    },
  },
  removed: { conn: "removed" },
  "tasks-empty": {},
  "tasks-working": {
    tasks: [{ id: "t1", text: "Put this month's bills in one folder", at: T0, mode: "do", status: "working", steps }],
  },
  "tasks-finished": {
    tasks: [
      { id: "t1", text: "Put my bills in one folder", at: T0, mode: "ask", status: "done", steps: steps.map((s) => ({ ...s, done: true })), result: "Your bills are in Documents, in the Bills folder." },
      { id: "t2", text: "Delete my old downloads", at: T0, mode: "ask", status: "failed", steps: [], result: "I can't reach the Downloads folder right now." },
    ],
  },
  "tasks-view-only": { level: "view_only" },
  "questions-empty": { tab: "questions" },
  "questions-two": {
    tab: "questions",
    questions: [
      { id: "q1", summary: "Delete 5 files?", details: ["old-installer.iso", "budget (copy).xlsx", "…and 3 more"], approveLabel: "Delete 5 files", where: "device", deadline: T0 + 8 * 60_000 },
      { id: "q2", summary: "Send the holiday budget to Sam?", details: [], approveLabel: "Send", where: "cloud", deadline: T0 + 90_000 },
    ],
  },
  "screen-empty": { tab: "screen" },
  "screen-ready": { tab: "screen", shot: { status: "ready", url: "data:image/jpeg;base64,AAAA", at: T0 - 12_000, width: 720, height: 405 } },
  "screen-error": { tab: "screen", shot: { status: "error", message: "Screen access is off on your computer. Turn it on in Plutos settings." } },
  "banner-offline": { online: false },
  "banner-reconnecting": { conn: "offline" },
  "banner-unreachable": { conn: "unreachable" },
  demo: { demo: true, computerName: "Demo computer" },
};

const ACTIONS = [
  "init",
  "setPhoneName",
  "startPairing",
  "cancelPairing",
  "retryPairing",
  "dismissPairFailure",
  "forget",
  "setTab",
  "sendTask",
  "stopTask",
  "answer",
  "refreshScreen",
  "useScannedLink",
  "startDemo",
  "leaveDemo",
  "wake",
  "sleep",
] as const;

export type FakeApp = { [K in (typeof ACTIONS)[number]]: jest.Mock };

/** A stand-in App over `state`; `set` changes the state like the real store does. */
export function fake(over: Partial<AppState> = {}) {
  let state: AppState = { ...base, ...over };
  const listeners = new Set<() => void>();
  const mocks = Object.fromEntries(ACTIONS.map((a) => [a, jest.fn(async () => {})])) as unknown as FakeApp;
  const app = {
    ...mocks,
    get: () => state,
    subscribe: (f: () => void) => {
      listeners.add(f);
      return () => listeners.delete(f);
    },
  };
  return {
    app: app as unknown as App,
    calls: mocks,
    get state() {
      return state;
    },
    set(p: Partial<AppState>) {
      state = { ...state, ...p };
      listeners.forEach((f) => f());
    },
  };
}
