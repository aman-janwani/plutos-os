// A pretend computer for demo mode: app-store reviewers and people without a
// Plutos computer can try every screen. It answers like the real link does,
// with the real message shapes, and never opens a socket.
import type { Answer, ClientEvents, ConnState } from "../link/client";
import type { Connection } from "../state/app";
import type { PendingQuestion, Request } from "../link/protocol";
import { DEMO_SCREEN_JPEG_BASE64, DEMO_SCREEN_SIZE } from "./screenData";

export const DEMO_NAME = "Demo computer";
const STEPS = ["Opening Files", "Finding last week's notes", "Making your timetable"];
const QUESTION: Omit<PendingQuestion, "id"> = {
  summary: "Delete 5 files?",
  details: ["5 old drafts in Documents"],
  approve_label: "Delete",
  where: "device",
};
const QUESTION_SECS = 600;

export class DemoComputer implements Connection {
  state: ConnState = "connecting";
  private timers: ReturnType<typeof setTimeout>[] = [];
  private open: PendingQuestion | null = null;
  private running = false;
  private n = 0;
  private readonly stepMs: number;

  constructor(
    private readonly ev: ClientEvents,
    timing: { stepMs?: number } = {},
  ) {
    this.stepMs = timing.stepMs ?? 1200;
  }

  start() {
    this.state = "live";
    this.ev.onState("live");
    this.ev.onHello({ protocol: 1, name: DEMO_NAME, level: "view_and_approve" });
  }

  stop() {
    this.clear();
    this.state = "offline";
  }

  nudge() {}

  private clear() {
    for (const t of this.timers) clearTimeout(t);
    this.timers = [];
  }

  private begin() {
    this.clear();
    this.running = true;
    STEPS.forEach((text, i) => {
      this.timers.push(
        setTimeout(() => this.ev.onEvent({ type: "progress", data: { phase: "running", step: i + 1, text } }), (i + 1) * this.stepMs),
      );
    });
    this.timers.push(
      setTimeout(() => {
        const q: PendingQuestion = { id: `demo-q${++this.n}`, ...QUESTION };
        this.open = q;
        this.ev.onEvent({ type: "question", data: { ...q, expires_in_secs: QUESTION_SECS } });
      }, STEPS.length * this.stepMs),
    );
  }

  private finish(how: "approved" | "declined") {
    const q = this.open;
    if (!q) return;
    this.open = null;
    this.running = false;
    this.ev.onEvent({ type: "question_closed", data: { id: q.id, how } });
    this.ev.onEvent(
      how === "approved"
        ? { type: "progress", data: { phase: "done", step: 0, text: "Done. Your timetable is ready and the old drafts are deleted." } }
        : { type: "progress", data: { phase: "stopped", step: 0, text: "Stopped. Nothing was deleted." } },
    );
  }

  async request(req: Request): Promise<Answer> {
    const done = (message: string): Answer => ({ ok: true, res: { type: "done", data: { message } } });
    switch (req.type) {
      case "ask":
      case "do":
        this.begin();
        return { ok: true, res: { type: "session", data: { phase: "starting", text: "", step: 0 } } };
      case "approve":
      case "decline":
        if (!this.open || this.open.id !== req.id) return { ok: true, res: { type: "refused", data: { message: "That question is no longer open." } } };
        this.finish(req.type === "approve" ? "approved" : "declined");
        return done(req.type === "approve" ? "Approved." : "Declined.");
      case "stop":
        if (this.running) {
          this.clear();
          const q = this.open;
          this.open = null;
          this.running = false;
          if (q) this.ev.onEvent({ type: "question_closed", data: { id: q.id, how: "declined" } });
          this.ev.onEvent({ type: "progress", data: { phase: "stopped", step: 0, text: "Stopped." } });
        }
        return done("Stopped.");
      case "pending":
        return { ok: true, res: { type: "pending", data: this.open ? [this.open] : [] } };
      case "snapshot":
        return { ok: true, res: { type: "snapshot", data: { ...DEMO_SCREEN_SIZE, jpeg_base64: DEMO_SCREEN_JPEG_BASE64 } } };
      case "status":
        return { ok: true, res: { type: "status", data: { protocol: 1, version: "demo", locked: false } } };
      case "history":
        return { ok: true, res: { type: "history", data: [] } };
      case "subscribe":
        return done("Subscribed.");
    }
  }
}
