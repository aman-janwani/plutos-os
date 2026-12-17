import { DemoComputer } from "../../src/demo/computer";
import type { ClientEvents } from "../../src/link/client";
import type { Ev } from "../../src/link/protocol";

function make() {
  const events: Ev[] = [];
  const states: string[] = [];
  const ev: ClientEvents = { onState: (s) => states.push(s), onHello: () => {}, onEvent: (e) => events.push(e) };
  return { events, states, demo: new DemoComputer(ev) };
}

beforeEach(() => jest.useFakeTimers());
afterEach(() => jest.useRealTimers());

describe("the demo computer", () => {
  it("shows three steps, then asks before deleting", async () => {
    const { events, demo } = make();
    demo.start();
    const a = await demo.request({ type: "do", goal: "Tidy my Downloads folder" });
    expect(a.ok).toBe(true);
    jest.advanceTimersByTime(3 * 1200);
    expect(events.map((e) => e.type)).toEqual(["progress", "progress", "progress", "question"]);
    expect(events.slice(0, 3).map((e) => (e.type === "progress" ? e.data.text : ""))).toEqual([
      "Opening Downloads",
      "Looking for files you no longer need",
      "Sorting the rest into folders",
    ]);
    const q = events[3]!;
    expect(q.type === "question" && q.data.summary).toBe("Delete 5 files?");
    expect(q.type === "question" && q.data.details).toEqual(["5 old installers in Downloads"]);
    expect(q.type === "question" && q.data.approve_label).toBe("Delete");
    expect(q.type === "question" && q.data.where).toBe("device");
    const p = await demo.request({ type: "pending" });
    expect(p.ok && p.res.type === "pending" && p.res.data.length).toBe(1);
  });

  it("approve answers ok and closes the question", async () => {
    const { events, demo } = make();
    await demo.request({ type: "ask", text: "tidy up" });
    jest.advanceTimersByTime(3 * 1200);
    const q = events.find((e) => e.type === "question")!;
    const id = q.type === "question" ? q.data.id : "";
    const a = await demo.request({ type: "approve", id, sig: "" });
    expect(a.ok).toBe(true);
    expect(events.some((e) => e.type === "question_closed" && e.data.id === id && e.data.how === "approved")).toBe(true);
    const p = await demo.request({ type: "pending" });
    expect(p.ok && p.res.type === "pending" && p.res.data).toEqual([]);
  });

  it("decline stops the task", async () => {
    const { events, demo } = make();
    await demo.request({ type: "do", goal: "x" });
    jest.advanceTimersByTime(3 * 1200);
    const q = events.find((e) => e.type === "question")!;
    await demo.request({ type: "decline", id: q.type === "question" ? q.data.id : "", sig: "" });
    const last = events[events.length - 1]!;
    expect(last.type === "progress" && last.data.phase).toBe("stopped");
  });

  it.each([
    ["Put my bills in one folder", "Finding this month's bills", "Move 6 bills into one folder?", "Your 6 bills are in Documents"],
    ["Add up my holiday budget", "Adding up travel, hotel and food", "Save the changes to Holiday budget?", "The total is 1,240"],
    ["Something else entirely", "Opening Downloads", "Delete 5 files?", "Your Downloads folder is tidy"],
  ])("%s: its own steps, question and ending", async (goal, step, question, ending) => {
    const { events, demo } = make();
    await demo.request({ type: "do", goal });
    jest.advanceTimersByTime(3 * 1200);
    expect(events.some((e) => e.type === "progress" && e.data.text === step)).toBe(true);
    const q = events.find((e) => e.type === "question")!;
    expect(q.type === "question" && q.data.summary).toBe(question);
    await demo.request({ type: "approve", id: q.type === "question" ? q.data.id : "", sig: "" });
    const last = events[events.length - 1]!;
    expect(last.type === "progress" && last.data.phase).toBe("done");
    expect(last.type === "progress" && last.data.text).toContain(ending);
  });

  it("refuses a second task until the first one ends", async () => {
    const { demo } = make();
    await demo.request({ type: "do", goal: "Tidy my Downloads folder" });
    const second = await demo.request({ type: "do", goal: "Put my bills in one folder" });
    expect(second.ok && second.res.type).toBe("refused");
    await demo.request({ type: "stop" });
    const third = await demo.request({ type: "do", goal: "Put my bills in one folder" });
    expect(third.ok && third.res.type).toBe("session");
  });

  it("takes a new task after a question nobody answered runs out", async () => {
    const { events, demo } = make();
    await demo.request({ type: "do", goal: "Tidy my Downloads folder" });
    jest.advanceTimersByTime(3 * 1200 + 600_000);
    const last = events[events.length - 1]!;
    expect(last.type === "progress" && last.data.phase).toBe("stopped");
    const next = await demo.request({ type: "do", goal: "Put my bills in one folder" });
    expect(next.ok && next.res.type).toBe("session");
  });

  it("snapshot answers with a picture", async () => {
    const { demo } = make();
    const a = await demo.request({ type: "snapshot" });
    expect(a.ok && a.res.type === "snapshot" && a.res.data.width).toBe(720);
    expect(a.ok && a.res.type === "snapshot" && a.res.data.jpeg_base64.length).toBeGreaterThan(1000);
  });

  it("goes live on start and honours the step timing", async () => {
    const events: Ev[] = [];
    const d = new DemoComputer({ onState: () => {}, onHello: () => {}, onEvent: (e) => events.push(e) }, { stepMs: 10 });
    d.start();
    expect(d.state).toBe("live");
    await d.request({ type: "do", goal: "x" });
    jest.advanceTimersByTime(30);
    expect(events.length).toBe(4);
    d.stop();
  });
});
