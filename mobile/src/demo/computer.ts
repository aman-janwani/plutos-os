// A pretend computer for demo mode: app-store reviewers and people without a
// Plutos computer can try every screen. It answers like the real link does,
// with the real message shapes, and never opens a socket.
import type { Answer, ClientEvents, ConnState } from "../link/client";
import type { Connection } from "../state/app";
import type { PendingQuestion, Request } from "../link/protocol";
import { DEMO_SCREEN_JPEG_BASE64, DEMO_SCREEN_SIZE } from "./screenData";

export const DEMO_NAME = "Demo computer";

/** What the pretend computer does for one kind of task: steps, one question, and how it ends. */
interface Script {
  /** Words in the task that pick this script. */
  words: RegExp;
  steps: string[];
  question: Omit<PendingQuestion, "id">;
  approved: string;
  declined: string;
}

const TIDY: Script = {
  words: /download|tidy/i,
  steps: ["Opening Downloads", "Looking for files you no longer need", "Sorting the rest into folders"],
  question: { summary: "Delete 5 files?", details: ["5 old installers in Downloads"], approve_label: "Delete", where: "device" },
  approved: "Done. Your Downloads folder is tidy and the 5 old installers are deleted.",
  declined: "Stopped. Nothing was deleted.",
};

const SCRIPTS: Script[] = [
  {
    words: /\bbills?\b/i,
    steps: ["Looking in Downloads and Documents", "Finding this month's bills", "Making a Bills folder"],
    question: {
      summary: "Move 6 bills into one folder?",
      details: ["Electricity.pdf", "Water.pdf", "Internet.pdf", "…and 3 more", "To: Documents, Bills"],
      approve_label: "Move them",
      where: "device",
    },
    approved: "Done. Your 6 bills are in Documents, in the Bills folder.",
    declined: "Stopped. Nothing was moved.",
  },
  {
    words: /holiday|budget|trip/i,
    steps: ["Opening Holiday budget", "Adding up travel, hotel and food", "Writing the total"],
    question: {
      summary: "Save the changes to Holiday budget?",
      details: ["Holiday budget.xlsx in Documents", "New total: 1,240"],
      approve_label: "Save",
      where: "device",
    },
    approved: "Done. Your holiday budget is saved. The total is 1,240.",
    declined: "Stopped. Nothing was saved.",
  },
];

/** The script for a task. Anything it doesn't know gets the Downloads tidy-up. */
function scriptFor(task: string): Script {
  return SCRIPTS.find((s) => s.words.test(task)) ?? TIDY;
}

const QUESTION_SECS = 600;

export class DemoComputer implements Connection {
  state: ConnState = "connecting";
  private timers: ReturnType<typeof setTimeout>[] = [];
  private open: PendingQuestion | null = null;
  private running = false;
  private n = 0;
  private script: Script = TIDY;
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

  private begin(task: string) {
    this.script = scriptFor(task);
    this.running = true;
    this.script.steps.forEach((text, i) => {
      this.timers.push(
        setTimeout(() => this.ev.onEvent({ type: "progress", data: { phase: "running", step: i + 1, text } }), (i + 1) * this.stepMs),
      );
    });
    this.timers.push(
      setTimeout(() => {
        const q: PendingQuestion = { id: `demo-q${++this.n}`, ...this.script.question };
        this.open = q;
        this.ev.onEvent({ type: "question", data: { ...q, expires_in_secs: QUESTION_SECS } });
        // Unanswered, it runs out like a real one; the demo must not stay busy for ever.
        this.timers.push(setTimeout(() => this.finish("declined"), QUESTION_SECS * 1000));
      }, this.script.steps.length * this.stepMs),
    );
  }

  private finish(how: "approved" | "declined") {
    const q = this.open;
    if (!q) return;
    this.clear();
    this.open = null;
    this.running = false;
    this.ev.onEvent({ type: "question_closed", data: { id: q.id, how } });
    this.ev.onEvent(
      how === "approved"
        ? { type: "progress", data: { phase: "done", step: 0, text: this.script.approved } }
        : { type: "progress", data: { phase: "stopped", step: 0, text: this.script.declined } },
    );
  }

  async request(req: Request): Promise<Answer> {
    const done = (message: string): Answer => ({ ok: true, res: { type: "done", data: { message } } });
    switch (req.type) {
      case "ask":
      case "do":
        // One task at a time, so an old question never outlives its task.
        if (this.running) return { ok: true, res: { type: "refused", data: { message: "The demo is still on the last task. Answer its question or stop it first." } } };
        this.begin(req.type === "do" ? req.goal : req.text);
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
