// The phone app's state: one store, plain data in, plain data out, so the
// screens are functions of it and the logic is testable without a browser.
import { LinkClient, type ConnState } from "../link/client";
import {
  createIdentity,
  forgetPairing,
  loadPairing,
  savePairing,
  staticKeyOf,
  type Level,
  type PairingRecord,
} from "../link/keystore";
import { cleanName, pair } from "../link/pairing";
import type { Answer } from "../link/client";
import type { Ev, Hello, PendingQuestion, Res, SessionPhase } from "../link/protocol";
import { parseQr, type QrError, type QrLink } from "../link/qrlink";
import { LinkError } from "../link/room";
import { noPush, type PushService } from "../push";

export type Tab = "tasks" | "questions" | "screen";
export type TaskStatus = "working" | "waiting" | "done" | "stopped" | "failed";

export interface Step {
  n: number;
  text: string;
  done: boolean;
}

export interface Task {
  id: string;
  text: string;
  at: number;
  /** "ask" sends words; "do" lets Plutos use the screen. */
  mode: "ask" | "do" | "computer";
  status: TaskStatus;
  steps: Step[];
  result?: string;
}

export interface Question {
  id: string;
  summary: string;
  details: string[];
  approveLabel: string;
  where: "device" | "cloud" | null;
  /** Local time, in ms, when it stops being open. */
  deadline: number;
  busy?: "approve" | "decline";
  error?: string;
}

export type Shot =
  | { status: "none" }
  | { status: "loading"; url?: string; at?: number }
  | { status: "ready"; url: string; at: number; width: number; height: number }
  | { status: "error"; message: string; url?: string; at?: number };

export type Boot =
  | { name: "loading" }
  | { name: "welcome"; problem?: QrError }
  | { name: "invite"; replaces?: string }
  | { name: "pairing"; stage: "connecting" | "code"; code?: string; computer?: string }
  | { name: "pair-failed"; reason: string; again: boolean }
  | { name: "main" };

export interface AppState {
  boot: Boot;
  conn: ConnState;
  online: boolean;
  computerName: string;
  level: Level;
  protocol: number;
  tab: Tab;
  tasks: Task[];
  questions: Question[];
  shot: Shot;
  phoneName: string;
  pushEnabled: boolean;
}

export interface Deps {
  load: () => Promise<PairingRecord | null>;
  save: (r: PairingRecord) => Promise<void>;
  forget: () => Promise<void>;
  WS?: typeof WebSocket;
  hash: () => string;
  clearHash: () => void;
  now: () => number;
  userAgent: () => string;
  push: PushService;
  online: () => boolean;
  /** Test seams for the connection's timings. */
  clientTimings?: { replyMs?: number; backoff?: number[]; unreachableAfter?: number };
}

export function browserDeps(): Deps {
  return {
    load: loadPairing,
    save: savePairing,
    forget: forgetPairing,
    hash: () => location.hash,
    clearHash: () => history.replaceState(null, "", location.pathname + location.search),
    now: () => Date.now(),
    userAgent: () => navigator.userAgent,
    push: noPush,
    online: () => navigator.onLine,
  };
}

/** A name for this phone from its browser, which the person can change. */
export function guessPhoneName(ua: string): string {
  if (/iPhone/.test(ua)) return "iPhone";
  if (/iPad/.test(ua)) return "iPad";
  const m = /Android[^;)]*;\s*([^;)]+?)(?:\s+Build|\))/.exec(ua);
  const model = m?.[1]?.trim();
  if (model && model !== "K" && !/^(Mobile|wv)$/.test(model)) return model;
  return /Android/.test(ua) ? "Android phone" : "My phone";
}

const QUESTION_LIFE_MS = 10 * 60_000;
const ACTIVE: TaskStatus[] = ["working"];

function initial(deps: Deps): AppState {
  return {
    boot: { name: "loading" },
    conn: "connecting",
    online: deps.online(),
    computerName: "",
    level: "view_and_approve",
    protocol: 1,
    tab: "tasks",
    tasks: [],
    questions: [],
    shot: { status: "none" },
    phoneName: guessPhoneName(deps.userAgent()),
    pushEnabled: false,
  };
}

export class App {
  private state: AppState;
  private listeners = new Set<() => void>();
  private client: LinkClient | null = null;
  private rec: PairingRecord | null = null;
  private invite: QrLink | null = null;
  private abort: AbortController | null = null;
  private seq = 0;
  private lastShotAt = 0;
  private timer: ReturnType<typeof setInterval> | null = null;

  constructor(readonly deps: Deps) {
    this.state = initial(deps);
  }

  // ------------------------------------------------------------- the store

  get = (): AppState => this.state;

  subscribe = (f: () => void): (() => void) => {
    this.listeners.add(f);
    return () => this.listeners.delete(f);
  };

  private set(patch: Partial<AppState>) {
    this.state = { ...this.state, ...patch };
    for (const f of this.listeners) f();
  }

  // -------------------------------------------------------------- starting

  async init() {
    const frag = this.deps.hash();
    let rec: PairingRecord | null = null;
    try {
      rec = await this.deps.load();
    } catch {
      rec = null;
    }
    this.rec = rec;
    if (frag && frag !== "#") {
      const q = parseQr(frag);
      this.deps.clearHash();
      if (q.ok) {
        this.invite = q.link;
        this.set({ boot: { name: "invite", replaces: rec?.computerName } });
        if (rec) this.connect(rec);
        return;
      }
      if (!rec) {
        this.set({ boot: { name: "welcome", problem: q.error } });
        return;
      }
    }
    if (rec) {
      this.connect(rec);
    } else {
      this.set({ boot: { name: "welcome" } });
    }
  }

  /** The person pasted a pairing link instead of scanning it. */
  usePastedLink(text: string) {
    const i = text.indexOf("#");
    const q = parseQr(i >= 0 ? text.slice(i) : text.trim());
    if (q.ok) {
      this.invite = q.link;
      this.set({ boot: { name: "invite", replaces: this.rec?.computerName } });
    } else {
      this.set({ boot: { name: "welcome", problem: q.error === "none" ? "unreadable" : q.error } });
    }
  }

  setPhoneName(name: string) {
    this.set({ phoneName: name });
  }

  private connect(rec: PairingRecord) {
    this.client?.stop();
    this.rec = rec;
    const client: LinkClient = new LinkClient(
      {
        relay: rec.relay,
        room: rec.room,
        computerKey: rec.computerKey,
        key: staticKeyOf(rec.identity),
        WS: this.deps.WS,
        ...this.deps.clientTimings,
      },
      {
        onState: (s) => {
          if (client !== this.client) return;
          this.set({ conn: s });
          if (s === "removed") this.set({ questions: [] });
        },
        onHello: (h) => client === this.client && this.onHello(h),
        onEvent: (e) => client === this.client && this.onEvent(e),
      },
    );
    this.client = client;
    this.set({
      boot: this.invite && this.state.boot.name === "invite" ? this.state.boot : { name: "main" },
      conn: "connecting",
      computerName: rec.computerName,
      level: rec.level,
    });
    client.start();
    this.startTicks();
  }

  /** The page came to the front or the network came back. */
  wake() {
    this.set({ online: this.deps.online() });
    this.client?.nudge();
  }

  setOnline(online: boolean) {
    this.set({ online });
    if (online) this.client?.nudge();
  }

  private startTicks() {
    if (this.timer) return;
    this.timer = setInterval(() => this.prune(), 1000);
  }

  private prune() {
    const now = this.deps.now();
    if (this.state.questions.some((q) => q.deadline <= now)) {
      this.set({ questions: this.state.questions.filter((q) => q.deadline > now) });
    }
  }

  dispose() {
    if (this.timer) clearInterval(this.timer);
    this.timer = null;
    this.abort?.abort();
    this.client?.stop();
  }

  // --------------------------------------------------------------- pairing

  async startPairing() {
    const qr = this.invite;
    if (!qr) return;
    const name = cleanName(this.state.phoneName);
    this.set({ phoneName: name, boot: { name: "pairing", stage: "connecting" } });
    this.abort = new AbortController();
    try {
      const identity = await createIdentity();
      const paired = await pair(
        qr,
        name,
        staticKeyOf(identity),
        { onCode: (code, computer) => this.set({ boot: { name: "pairing", stage: "code", code, computer } }), signal: this.abort.signal },
        { WS: this.deps.WS },
      );
      const rec: PairingRecord = {
        version: 1,
        identity,
        computerKey: qr.computerKey,
        room: paired.room,
        relay: qr.relay,
        computerName: paired.name || "Your computer",
        level: paired.level,
        pairedAt: this.deps.now(),
      };
      if (!/^[0-9a-f]{32}$/.test(paired.room)) throw new LinkError("protocol", "The computer sent a room this phone can't use.");
      await this.deps.save(rec);
      this.invite = null;
      this.tasksReset();
      this.connect(rec);
      this.set({ boot: { name: "main" } });
    } catch (e) {
      const err = e instanceof LinkError ? e : null;
      if (err?.reason === "closed" && this.abort?.signal.aborted) return;
      const message =
        err?.reason === "no-reply"
          ? "The computer didn't answer. The QR may have expired (it lasts 5 minutes) or already been used. Make a new one in Plutos settings."
          : err?.reason === "denied"
            ? "The computer didn't allow this phone. If you meant to, make a new QR and try again."
            : err?.reason === "network"
              ? "Couldn't reach the relay. Check this phone's connection and try again."
              : err?.reason === "wrong-computer"
                ? "This isn't the computer in the QR. Nothing was paired."
                : err?.reason === "newer"
                  ? "This computer needs a newer version of this app."
                  : "Pairing didn't work. Make a new QR in Plutos settings and try again.";
      this.set({ boot: { name: "pair-failed", reason: message, again: err?.reason === "network" } });
    } finally {
      this.abort = null;
    }
  }

  cancelPairing() {
    this.abort?.abort();
    this.set({ boot: this.rec ? { name: "main" } : { name: "welcome" } });
    if (this.rec && !this.client) this.connect(this.rec);
  }

  retryPairing() {
    this.set({ boot: { name: "invite", replaces: this.rec?.computerName } });
  }

  dismissPairFailure() {
    this.invite = null;
    this.set({ boot: this.rec ? { name: "main" } : { name: "welcome" } });
  }

  /** Forget this computer: remove the key and the record from this phone. */
  async forget() {
    this.client?.stop();
    this.client = null;
    this.rec = null;
    await this.deps.forget().catch(() => {});
    this.tasksReset();
    this.set({ boot: { name: "welcome" }, conn: "connecting", computerName: "" });
  }

  private tasksReset() {
    this.set({ tasks: [], questions: [], shot: { status: "none" }, tab: "tasks" });
  }

  // --------------------------------------------------------------- events

  private onHello(h: Hello) {
    this.set({ computerName: h.name, level: h.level, protocol: h.protocol });
    if (this.rec && (this.rec.computerName !== h.name || this.rec.level !== h.level)) {
      this.rec = { ...this.rec, computerName: h.name, level: h.level };
      void this.deps.save(this.rec).catch(() => {});
    }
  }

  private onEvent(ev: Ev) {
    switch (ev.type) {
      case "progress":
        this.progress(ev.data.phase, ev.data.step, ev.data.text);
        break;
      case "session":
        this.progress(ev.data.phase, ev.data.step, ev.data.text);
        break;
      case "question":
        this.addQuestion(ev.data, ev.data.expires_in_secs);
        break;
      case "question_closed":
        this.set({ questions: this.state.questions.filter((q) => q.id !== ev.data.id) });
        break;
      default:
        break;
    }
  }

  private addQuestion(q: PendingQuestion, secs?: number) {
    const deadline = this.deps.now() + (secs !== undefined ? secs * 1000 : QUESTION_LIFE_MS);
    const mine: Question = {
      id: q.id,
      summary: q.summary,
      details: q.details ?? [],
      approveLabel: q.approve_label || "Do it",
      where: q.where === "cloud" ? "cloud" : q.where === "device" ? "device" : null,
      deadline,
    };
    const have = this.state.questions.find((x) => x.id === q.id);
    this.set({
      questions: have
        ? this.state.questions.map((x) => (x.id === q.id ? { ...x, ...mine, busy: x.busy } : x))
        : [...this.state.questions, mine],
    });
  }

  private progress(phase: SessionPhase, step: number, text: string) {
    let tasks = this.state.tasks;
    let i = tasks.findLastIndex((t) => ACTIVE.includes(t.status));
    const final = phase === "done" || phase === "gave_up" || phase === "stopped" || phase === "limit_reached";
    if (i < 0) {
      if (final) return;
      // Something started on the computer itself.
      tasks = [...tasks, { id: `c${++this.seq}`, text: "Started on your computer", at: this.deps.now(), mode: "computer", status: "working", steps: [] }];
      i = tasks.length - 1;
    }
    const t = tasks[i] as Task;
    let steps = t.steps;
    if (text && step > 0) {
      const have = steps.find((s) => s.n === step);
      steps = have
        ? steps.map((s) => (s.n === step ? { ...s, text } : s))
        : [...steps.map((s) => ({ ...s, done: true })), { n: step, text, done: false }];
    }
    let status: TaskStatus = t.status;
    let result = t.result;
    if (phase === "done") {
      status = "done";
      steps = steps.map((s) => ({ ...s, done: true }));
      result = text || result;
    } else if (phase === "gave_up" || phase === "limit_reached") {
      status = "failed";
      result = text || (phase === "gave_up" ? "Plutos couldn't finish this." : "Plutos reached its limit and stopped.");
    } else if (phase === "stopped") {
      status = "stopped";
      result = text || "Stopped.";
    } else if (phase === "paused" || phase === "handed_over") {
      status = "waiting";
      result = text || result;
    } else if (t.status === "waiting") {
      status = "working";
    }
    this.set({ tasks: tasks.map((x, k) => (k === i ? { ...t, steps, status, result } : x)) });
    if (step > 0 && this.state.tab === "screen" && !final) this.refreshScreen(true);
  }

  // -------------------------------------------------------------- actions

  setTab(tab: Tab) {
    this.set({ tab });
    if (tab === "screen" && this.state.shot.status === "none" && this.state.conn === "live") this.refreshScreen();
  }

  canChange(): boolean {
    return this.state.level === "view_and_approve";
  }

  async sendTask(text: string, mode: "ask" | "do") {
    const t = text.trim();
    if (!t) return;
    const id = `t${++this.seq}`;
    const task: Task = { id, text: t, at: this.deps.now(), mode, status: "working", steps: [] };
    this.set({ tasks: [...this.state.tasks, task] });
    const c = this.client;
    const a = await (c ? c.request(mode === "ask" ? { type: "ask", text: t } : { type: "do", goal: t }) : Promise.resolve<Answer>({ ok: false, why: "Not connected to your computer." }));
    this.patchTask(id, this.afterAnswer(a, mode));
  }

  private afterAnswer(a: Answer, mode: "ask" | "do"): Partial<Task> {
    if (!a.ok) return { status: "failed", result: a.why };
    const res: Res = a.res;
    switch (res.type) {
      case "done":
        // A screen task has only started: its steps arrive as events.
        return mode === "do" ? {} : { status: "done", result: res.data.message };
      case "needs_approval":
        this.addQuestion(res.data);
        return { status: "waiting", result: "Waiting for your answer on the Questions tab." };
      case "refused":
      case "error":
        return { status: "failed", result: res.data.message };
      case "session":
        return {};
      default:
        return { status: "done" };
    }
  }

  private patchTask(id: string, patch: Partial<Task>) {
    this.set({ tasks: this.state.tasks.map((t) => (t.id === id ? { ...t, ...patch, steps: patch.status === "done" ? t.steps.map((s) => ({ ...s, done: true })) : t.steps } : t)) });
  }

  async stopTask() {
    await this.client?.request({ type: "stop" });
  }

  async answer(id: string, yes: boolean) {
    const mark = (patch: Partial<Question>) =>
      this.set({ questions: this.state.questions.map((q) => (q.id === id ? { ...q, ...patch } : q)) });
    mark({ busy: yes ? "approve" : "decline", error: undefined });
    const a = (await this.client?.request(yes ? { type: "approve", id } : { type: "decline", id })) ?? { ok: false as const, why: "Not connected to your computer." };
    if (a.ok && (a.res.type === "done" || a.res.type === "pending")) {
      // The question_closed event normally removes it first; make sure.
      this.set({ questions: this.state.questions.filter((q) => q.id !== id) });
      return;
    }
    const why = a.ok ? (a.res.type === "refused" || a.res.type === "error" ? a.res.data.message : "That didn't go through.") : a.why;
    mark({ busy: undefined, error: why });
    // A late or second answer: ask what is still open.
    void this.syncQuestions();
  }

  private async syncQuestions() {
    const a = await this.client?.request({ type: "pending" });
    if (a?.ok && a.res.type === "pending") {
      const open = new Set(a.res.data.map((q) => q.id));
      this.set({ questions: this.state.questions.filter((q) => open.has(q.id) || q.busy) });
    }
  }

  async refreshScreen(quiet = false) {
    const now = this.deps.now();
    if (this.state.shot.status === "loading") return;
    if (quiet && now - this.lastShotAt < 3000) return;
    this.lastShotAt = now;
    const s = this.state.shot;
    const prev = "url" in s ? s.url : undefined;
    const prevAt = "at" in s ? s.at : undefined;
    this.set({ shot: { status: "loading", url: prev, at: prevAt } });
    const a = (await this.client?.request({ type: "snapshot" })) ?? { ok: false as const, why: "Not connected to your computer." };
    if (a.ok && a.res.type === "snapshot") {
      const d = a.res.data;
      this.set({ shot: { status: "ready", url: `data:image/jpeg;base64,${d.jpeg_base64}`, at: this.deps.now(), width: d.width, height: d.height } });
      return;
    }
    const message = a.ok ? (a.res.type === "refused" || a.res.type === "error" ? a.res.data.message : "The computer didn't send a picture.") : a.why;
    this.set({ shot: { status: "error", message, url: prev, at: prevAt } });
  }

  async enablePush() {
    const r = await this.deps.push.subscribe();
    this.set({ pushEnabled: r.status === "subscribed" });
  }
}

