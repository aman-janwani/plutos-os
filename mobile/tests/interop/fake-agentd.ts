// A pretend agentd: a Unix socket speaking agentd's JSON lines, recording every
// request. It answers the way the link's own test double does, so the real
// link service (pikko-linkd) has something to talk to.
import { randomUUID } from "node:crypto";
import { createServer, type Server, type Socket } from "node:net";
import { rmSync } from "node:fs";

type Json = Record<string, any>;

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

export class FakeAgentd {
  readonly seen: Json[] = [];
  readonly questions: Json[] = [];
  private server: Server;
  private subscribers = new Set<Socket>();

  constructor(readonly path: string) {
    rmSync(path, { force: true });
    this.server = createServer((s) => this.onConnection(s));
  }

  listen(): Promise<void> {
    return new Promise((resolve) => this.server.listen(this.path, resolve));
  }

  async close() {
    for (const s of this.subscribers) s.destroy();
    await new Promise((r) => this.server.close(r));
  }

  /** What phones asked for, with the on_behalf wrapper taken off. */
  phoneRequests(): { from: string; request: Json }[] {
    return this.seen.filter((r) => r.type === "on_behalf").map((r) => ({ from: r.from, request: r.request }));
  }

  emit(ev: Json) {
    // agentd's question ids are UUIDs, and the link silently skips an event
    // it can't read, so a made-up id would never reach the phone.
    if ((ev.type === "question" || ev.type === "question_closed") && !UUID.test(String(ev.data?.id))) {
      throw new Error(`agentd question ids are UUIDs, not ${JSON.stringify(ev.data?.id)}: the link would drop this event`);
    }
    for (const s of this.subscribers) s.write(JSON.stringify(ev) + "\n");
  }

  /** A question raised on the computer, as agentd raises one: kept as pending and announced. */
  raise(q: { summary: string; details: string[]; approve_label: string; where: "device" | "cloud" }): Json {
    const pending = { id: randomUUID(), ...q };
    this.questions.push(pending);
    this.emit({ type: "question", data: { id: pending.id, summary: q.summary, approve_label: q.approve_label, where: q.where, expires_in_secs: 600 } });
    return pending;
  }

  private status(): Json {
    return { type: "status", data: { protocol: 4, version: "interop", device_only: true, cloud_configured: false, safe_mode: null, locked: false } };
  }

  private onConnection(s: Socket) {
    let buf = "";
    s.on("error", () => {});
    s.on("close", () => this.subscribers.delete(s));
    s.on("data", (d) => {
      buf += d.toString();
      let i: number;
      while ((i = buf.indexOf("\n")) >= 0) {
        const line = buf.slice(0, i);
        buf = buf.slice(i + 1);
        if (line.trim()) this.onLine(s, JSON.parse(line));
      }
    });
  }

  private reply(s: Socket, v: Json) {
    s.write(JSON.stringify(v) + "\n");
  }

  private onLine(s: Socket, req: Json) {
    this.seen.push(req);
    if (req.type === "subscribe") {
      this.subscribers.add(s);
      this.reply(s, this.status());
      return;
    }
    const inner: Json = req.type === "on_behalf" ? req.request : req;
    switch (inner.type) {
      case "status":
        return this.reply(s, this.status());
      case "pending":
        return this.reply(s, { type: "pending", data: this.questions });
      case "question_details":
        return this.reply(s, { type: "pending", data: this.questions.filter((q) => q.id === inner.id) });
      case "history":
        return this.reply(s, { type: "history", data: [] });
      case "ask": {
        const q = this.raise({ summary: "Delete 5 files?", details: ["old.iso"], approve_label: "Delete", where: "device" });
        return this.reply(s, { type: "needs_approval", data: { ...q, not_run: [] } });
      }
      case "approve":
      case "decline": {
        const at = this.questions.findIndex((q) => q.id === inner.id);
        if (at >= 0) this.questions.splice(at, 1);
        this.emit({ type: "question_closed", data: { id: inner.id, how: inner.type === "approve" ? "approved" : "declined" } });
        return this.reply(s, { type: "done", data: { message: inner.type === "approve" ? "Done." : "Left alone." } });
      }
      case "do":
        this.emit({ type: "progress", data: { phase: "running", step: 1, text: "Opening the settings page" } });
        return this.reply(s, { type: "done", data: { message: "Started." } });
      case "stop":
        return this.reply(s, { type: "done", data: { message: "Stopped." } });
      case "snapshot":
        return this.reply(s, { type: "snapshot", data: { width: 720, height: 405, jpeg_base64: "/9j/4AAQSkZJRgABAQEASABIAAD/2wBDAP//////////////////////////////////////////////////////////////////////////////////////wAALCAABAAEBAREA/8QAFAABAAAAAAAAAAAAAAAAAAAACv/EABQQAQAAAAAAAAAAAAAAAAAAAAD/2gAIAQEAAD8AKp//2Q==" } });
      default:
        return this.reply(s, { type: "error", data: { message: "unexpected" } });
    }
  }
}
