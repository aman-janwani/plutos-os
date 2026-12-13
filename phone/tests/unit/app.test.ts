import { describe, expect, it, vi } from "vitest";
import { App, guessPhoneName, type Deps } from "../../src/state/app";
import { noPush } from "../../src/push";
import type { Ev } from "../../src/link/protocol";

function deps(over: Partial<Deps> = {}): Deps & { cleared: number; clock: { t: number } } {
  const clock = { t: 1_000_000 };
  const d = {
    load: async () => null,
    save: async () => {},
    forget: async () => {},
    hash: () => "",
    clearHash: () => void (d.cleared += 1),
    now: () => clock.t,
    userAgent: () => "",
    push: noPush,
    online: () => true,
    cleared: 0,
    clock,
    ...over,
  };
  return d;
}

const emit = (app: App, ev: Ev) => (app as unknown as { onEvent(e: Ev): void }).onEvent(ev);
const room = "00112233445566778899aabbccddeeff";
const link = `#v=1&r=${room}&k=${"a".repeat(64)}&s=${"b".repeat(64)}&u=wss%3A%2F%2Frelay.example`;

describe("starting", () => {
  it("shows the welcome screen when nothing is paired", async () => {
    const app = new App(deps());
    await app.init();
    expect(app.get().boot).toEqual({ name: "welcome" });
  });
  it("reads the QR link, removes it from the address bar and offers to pair", async () => {
    const d = deps({ hash: () => link });
    const app = new App(d);
    await app.init();
    expect(app.get().boot).toEqual({ name: "invite", replaces: undefined });
    expect(d.cleared).toBe(1);
  });
  it("says so when the link can't be read", async () => {
    const app = new App(deps({ hash: () => "#v=1&r=zz" }));
    await app.init();
    expect(app.get().boot).toEqual({ name: "welcome", problem: "unreadable" });
  });
  it("takes a pasted link, with or without the address in front", () => {
    const app = new App(deps());
    app.usePastedLink(`https://phone.example/${link}`);
    expect(app.get().boot.name).toBe("invite");
    const other = new App(deps());
    other.usePastedLink("hello");
    expect(other.get().boot).toEqual({ name: "welcome", problem: "unreadable" });
  });
  it("guesses a name for the phone", () => {
    expect(guessPhoneName("Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X)")).toBe("iPhone");
    expect(guessPhoneName("Mozilla/5.0 (Linux; Android 14; Pixel 8 Build/UD1A) Chrome/120 Mobile")).toBe("Pixel 8");
    expect(guessPhoneName("Mozilla/5.0 (Linux; Android 10; K) Chrome/120 Mobile")).toBe("Android phone");
    expect(guessPhoneName("curl")).toBe("My phone");
  });
});

describe("steps from the computer", () => {
  it("a screen task shows each step, marks earlier ones done, and finishes", () => {
    const app = new App(deps());
    (app as unknown as { set(p: object): void }).set({ tasks: [{ id: "t1", text: "x", at: 0, mode: "do", status: "working", steps: [] }] });
    emit(app, { type: "progress", data: { phase: "running", step: 1, text: "Opening settings" } });
    emit(app, { type: "progress", data: { phase: "running", step: 2, text: "Finding the page" } });
    let t = app.get().tasks[0]!;
    expect(t.steps).toEqual([
      { n: 1, text: "Opening settings", done: true },
      { n: 2, text: "Finding the page", done: false },
    ]);
    // The same step with new words updates it in place.
    emit(app, { type: "progress", data: { phase: "running", step: 2, text: "Finding the Wi-Fi page" } });
    expect(app.get().tasks[0]!.steps[1]!.text).toBe("Finding the Wi-Fi page");
    emit(app, { type: "progress", data: { phase: "done", step: 2, text: "All done" } });
    t = app.get().tasks[0]!;
    expect(t.status).toBe("done");
    expect(t.steps.every((s) => s.done)).toBe(true);
    expect(t.result).toBe("All done");
  });
  it("shows what was started on the computer, and ignores a finish with nothing running", () => {
    const app = new App(deps());
    emit(app, { type: "progress", data: { phase: "done", step: 0, text: "" } });
    expect(app.get().tasks).toHaveLength(0);
    emit(app, { type: "progress", data: { phase: "running", step: 1, text: "Opening a file" } });
    expect(app.get().tasks[0]).toMatchObject({ mode: "computer", status: "working", text: "Started on your computer" });
  });
  it("gave up, stopped and the limit are told plainly", () => {
    for (const [phase, status] of [["gave_up", "failed"], ["stopped", "stopped"], ["limit_reached", "failed"]] as const) {
      const app = new App(deps());
      emit(app, { type: "progress", data: { phase: "running", step: 1, text: "a" } });
      emit(app, { type: "progress", data: { phase, step: 1, text: "" } });
      expect(app.get().tasks[0]!.status).toBe(status);
      expect(app.get().tasks[0]!.result).toBeTruthy();
    }
  });
});

describe("questions", () => {
  const q = { id: "q1", summary: "Delete 5 files?", details: ["a"], approve_label: "Delete", where: "device" as const, expires_in_secs: 600 };
  it("opens with the computer's own wording, and closes when answered anywhere", () => {
    const d = deps();
    const app = new App(d);
    emit(app, { type: "question", data: q });
    expect(app.get().questions[0]).toMatchObject({ id: "q1", approveLabel: "Delete", where: "device", deadline: d.clock.t + 600_000 });
    emit(app, { type: "question", data: { ...q, summary: "Delete 5 files? (updated)" } });
    expect(app.get().questions).toHaveLength(1);
    emit(app, { type: "question_closed", data: { id: "q1", how: "approved" } });
    expect(app.get().questions).toHaveLength(0);
  });
  it("falls back to 'Do it' and drops a question after its ten minutes", () => {
    vi.useFakeTimers();
    const d = deps();
    const app = new App(d);
    emit(app, { type: "question", data: { id: "q2", summary: "Sure?", expires_in_secs: 5 } });
    expect(app.get().questions[0]!.approveLabel).toBe("Do it");
    d.clock.t += 6000;
    (app as unknown as { prune(): void }).prune();
    expect(app.get().questions).toHaveLength(0);
    vi.useRealTimers();
  });
});
