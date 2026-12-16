// The phone app's state: one store, plain data in, plain data out, so the
// screens are functions of it and the logic is testable without a phone.
import { getDeviceName } from "react-native-device-info";
import { ALLOW_LOCAL_WS } from "../config";
import { fromBase64, toBase64 } from "../link/bytes";
import { LinkClient, type Answer, type ClientConfig, type ClientEvents, type ConnState } from "../link/client";
import {
  forgetPairing,
  loadPairing,
  savePairing,
  staticKeyOf,
  type Level,
  type PairingRecord,
} from "../link/keystore";
import { DemoComputer, DEMO_NAME } from "../demo/computer";
import { cleanName, pair } from "../link/pairing";
import type { Ev, Hello, PendingQuestion, Request, Res, SessionPhase } from "../link/protocol";
import { parseQr, relayUrl, type QrError, type QrLink } from "../link/qrlink";
import { LinkError } from "../link/room";
import { randomSecret, rawStaticKey, type StaticKey } from "../noise/noise";
import { answerMessage, approvalKey, ApprovalKeyError, type ApprovalKey } from "../native/approvalKey";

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
  /** The approval key can never sign again: the only way on is to pair again. */
  pairAgain?: boolean;
}

export type Shot =
  | { status: "none" }
  | { status: "loading"; url?: string; at?: number }
  | { status: "ready"; url: string; at: number; width: number; height: number }
  | { status: "error"; message: string; url?: string; at?: number };

export type Boot =
  | { name: "loading" }
  | { name: "welcome"; problem?: QrError | "unpaired" }
  | { name: "invite"; replaces?: string }
  | { name: "pairing"; stage: "connecting" | "code"; code?: string; computer?: string }
  | { name: "pair-failed"; reason: string; again: boolean }
  | { name: "main" }
  | { name: "demo" };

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
  demo: boolean;
}

/** How long to wait for the fingerprint or face prompt before giving up. */
const SIGN_MS = 120_000;

type Signed = Awaited<ReturnType<ApprovalKey["sign"]>>;

/** The prompt can hang forever if Android destroys the activity under it. */
function signWithin(p: Promise<Signed>, ms: number): Promise<Signed> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<Signed>((res) => {
    timer = setTimeout(() => res({ ok: false, error: "unavailable" }), ms);
  });
  return Promise.race([p, late]).finally(() => clearTimeout(timer));
}

/** What the app needs from a connection; LinkClient is one, and demo mode can stand in. */
export interface Connection {
  start(): void;
  stop(): void;
  /** Try now; `awayMs` is how long the app was in the background. */
  nudge(awayMs?: number): void;
  request(req: Request): Promise<Answer>;
  state: ConnState;
}

export interface Deps {
  load: () => Promise<PairingRecord | null>;
  save: (r: PairingRecord) => Promise<void>;
  forget: () => Promise<void>;
  WS?: typeof WebSocket;
  now: () => number;
  online: () => boolean;
  deviceName: () => Promise<string>;
  /** Makes the connection; demo mode can stand in. Defaults to a LinkClient. */
  connection?: (cfg: ClientConfig, ev: ClientEvents) => Connection;
  approvalKey: ApprovalKey;
  /** Test seams for the connection's timings. */
  clientTimings?: { replyMs?: number; backoff?: number[]; unreachableAfter?: number };
}

export function rnDeps(): Deps {
  return {
    load: loadPairing,
    save: savePairing,
    forget: forgetPairing,
    now: () => Date.now(),
    online: () => true,
    deviceName: () => getDeviceName(),
    approvalKey,
  };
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
    phoneName: "My phone",
    pushEnabled: false,
    demo: false,
  };
}

export class App {
  private state: AppState;
  private listeners = new Set<() => void>();
  private client: Connection | null = null;
  private rec: PairingRecord | null = null;
  private invite: QrLink | null = null;
  private abort: AbortController | null = null;
  /** True once a new approval key has replaced the old one while a computer was already paired. */
  private oldKeyReplaced = false;
  /** True once the computer has accepted this phone: too late to cancel. */
  private pairDone = false;
  private seq = 0;
  private lastShotAt = 0;
  private timer: ReturnType<typeof setInterval> | null = null;
  /** When the app went to the background, or null while it is in front. */
  private awayAt: number | null = null;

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
    let rec: PairingRecord | null = null;
    try {
      rec = await this.deps.load();
    } catch {
      rec = null;
    }
    this.rec = rec;
    try {
      const name = (await this.deps.deviceName()).trim();
      if (name) this.set({ phoneName: cleanName(name) });
    } catch {
      // keep the default name
    }
    if (rec) {
      this.connect(rec);
    } else {
      this.set({ boot: { name: "welcome" } });
    }
  }

  /** The person scanned a pairing QR (or pasted its link): the whole text, URL and all. */
  useScannedLink(text: string) {
    const q = parseQr(text.trim(), { allowLocalWs: ALLOW_LOCAL_WS });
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
    const computerKey = fromBase64(rec.computerKey);
    let key: StaticKey | null = null;
    try {
      key = staticKeyOf(rec);
    } catch {
      key = null;
    }
    const roomOk = /^[0-9a-f]{32}$/i.test(rec.room);
    const relayOk = relayUrl(rec.relay, { allowLocalWs: ALLOW_LOCAL_WS }) !== null;
    if (!computerKey || computerKey.length !== 32 || !key || !roomOk || !relayOk) {
      // A damaged record can't connect: forget it so the next launch doesn't repeat this.
      this.rec = null;
      this.deps.forget().catch(() => {});
      this.set({ boot: { name: "welcome" } });
      return;
    }
    const make = this.deps.connection ?? ((cfg: ClientConfig, ev: ClientEvents): Connection => new LinkClient(cfg, ev));
    const client: Connection = make(
      {
        relay: rec.relay,
        room: rec.room,
        computerKey,
        key,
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

  /** The app went to the background. */
  sleep() {
    if (this.awayAt === null) this.awayAt = this.deps.now();
  }

  /** The page came to the front or the network came back. */
  wake() {
    const away = this.awayAt === null ? 0 : this.deps.now() - this.awayAt;
    this.awayAt = null;
    this.set({ online: this.deps.online() });
    this.client?.nudge(away);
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
      const secret = randomSecret();
      const linkKey = toBase64(secret);
      // The hardware key comes first: the computer needs its public half at pairing.
      // Making the key deletes any old one first, even if making it then fails,
      // so from here the old pairing can't answer any more.
      this.oldKeyReplaced = this.rec !== null;
      const approvalPublic = await this.deps.approvalKey.create();
      if (this.abort.signal.aborted) {
        // Cancelled while the key was being made.
        if (this.oldKeyReplaced) await this.dropOldPairing();
        else await this.deps.approvalKey.remove().catch(() => {});
        return;
      }
      const paired = await pair(
        qr,
        name,
        rawStaticKey(secret),
        approvalPublic,
        { onCode: (code, computer) => this.set({ boot: { name: "pairing", stage: "code", code, computer } }), signal: this.abort.signal },
        { WS: this.deps.WS },
      );
      this.pairDone = true;
      const rec: PairingRecord = {
        version: 2,
        linkKey,
        approvalKey: approvalPublic,
        computerKey: toBase64(qr.computerKey),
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
      if (this.oldKeyReplaced) {
        await this.dropOldPairing();
        return;
      }
      const message =
        err?.reason === "no-reply"
          ? "The computer didn't answer. The QR may have expired (it lasts 5 minutes) or already been used. Make a new one in Plutos settings."
          : err?.reason === "denied"
            ? "The computer didn't allow this phone. If you meant to, make a new QR and try again."
            : err?.reason === "network"
              ? "Couldn't reach the relay. Check this phone's connection and try again."
              : err?.reason === "wrong-computer"
                ? "This isn't the computer in the QR. Nothing was paired."
                : err?.reason === "older"
                  ? "Update Plutos on your computer"
                  : e instanceof ApprovalKeyError
                    ? "This phone couldn't make its approval key. Check that a screen lock, fingerprint or face is set up, then try again."
                    : err?.reason === "newer"
                      ? "This computer needs a newer version of this app."
                      : "Pairing didn't work. Make a new QR in Plutos settings and try again.";
      this.set({ boot: { name: "pair-failed", reason: message, again: err?.reason === "network" } });
    } finally {
      this.abort = null;
      this.oldKeyReplaced = false;
      this.pairDone = false;
    }
  }

  /** The new approval key replaced the old one, so the old pairing is dead: forget it. */
  private async dropOldPairing() {
    this.oldKeyReplaced = false;
    this.client?.stop();
    this.client = null;
    this.rec = null;
    this.invite = null;
    // The new key was never given to a computer.
    await this.deps.approvalKey.remove().catch(() => {});
    await this.deps.forget().catch(() => {});
    this.tasksReset();
    this.set({ boot: { name: "welcome", problem: "unpaired" }, conn: "connecting", computerName: "" });
  }

  cancelPairing() {
    // Once the computer has allowed this phone, only the save is left; let it finish.
    if (this.pairDone) return;
    this.abort?.abort();
    if (this.oldKeyReplaced) {
      this.dropOldPairing().catch(() => {});
      return;
    }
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

  /** Try every screen with a pretend computer. Nothing is stored and nothing touches the network. */
  startDemo() {
    this.client?.stop();
    const client: Connection = new DemoComputer({
      onState: (s) => client === this.client && this.set({ conn: s }),
      onHello: (h) => client === this.client && this.set({ computerName: h.name, level: h.level, protocol: h.protocol }),
      onEvent: (e) => client === this.client && this.onEvent(e),
    });
    this.client = client;
    this.tasksReset();
    this.set({ demo: true, boot: { name: "main" }, conn: "connecting", computerName: DEMO_NAME, level: "view_and_approve" });
    client.start();
    this.startTicks();
  }

  /** Leave the demo for the welcome screen. Stores nothing. */
  leaveDemo() {
    this.client?.stop();
    this.client = null;
    this.tasksReset();
    this.set({ demo: false, boot: { name: "welcome" }, conn: "connecting", computerName: "" });
  }

  /** Forget this computer: remove the key and the record from this phone. */
  async forget() {
    this.client?.stop();
    this.client = null;
    this.rec = null;
    await this.deps.approvalKey.remove().catch(() => {});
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
      this.deps.save(this.rec).catch(() => {});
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
    let i = -1;
    for (let k = tasks.length - 1; k >= 0; k--) {
      if (ACTIVE.includes((tasks[k] as Task).status)) {
        i = k;
        break;
      }
    }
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
    mark({ busy: yes ? "approve" : "decline", error: undefined, pairAgain: undefined });
    // The computer only believes an answer the phone's hardware key signed (the demo has no computer to check).
    let sig = "";
    if (!this.state.demo) {
      if (!this.client || !this.rec || this.state.conn !== "live") {
        // No computer to send it to: don't ask for a fingerprint first.
        mark({ busy: undefined, error: "Not connected to your computer." });
        return;
      }
      const reason = this.state.questions.find((q) => q.id === id)?.summary ?? "";
      const asked = this.deps.approvalKey.sign(answerMessage(this.rec.room, id, yes), reason).catch((): Signed => ({ ok: false, error: "unavailable" }));
      const signed = await signWithin(asked, SIGN_MS);
      if (!signed.ok) {
        const error =
          signed.error === "cancelled"
            ? undefined
            : signed.error === "invalidated"
              ? "Your phone's security settings changed. Pair this phone again."
              : "Your phone couldn't confirm it's you. Try again.";
        mark({ busy: undefined, error, pairAgain: signed.error === "invalidated" || undefined });
        return;
      }
      sig = signed.sig;
    }
    const a = (await this.client?.request(yes ? { type: "approve", id, sig } : { type: "decline", id, sig })) ?? {
      ok: false as const,
      why: "Not connected to your computer.",
    };
    if (a.ok && (a.res.type === "done" || a.res.type === "pending")) {
      // The question_closed event normally removes it first; make sure.
      this.set({ questions: this.state.questions.filter((q) => q.id !== id) });
      return;
    }
    const why = a.ok ? (a.res.type === "refused" || a.res.type === "error" ? a.res.data.message : "That didn't go through.") : a.why;
    mark({ busy: undefined, error: why });
    // A late or second answer: ask what is still open.
    this.syncQuestions().catch(() => {});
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
}
