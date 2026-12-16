// The proof that the phone app's Noise code and the real pikko-link agree:
// pair with a real pikko-linkd through a real plutos-relay (tag v0.1.0), then
// send an allowed request and see it reach (a pretend) agentd, send a
// forbidden one and see it refused, answer a question, and get removed.
import { randomSecret, rawStaticKey } from "../../src/noise/noise";
import { WebSocket as NodeWS } from "./node-ws";
import { LinkClient, type ConnState } from "../../src/link/client";
import { pair } from "../../src/link/pairing";
import { parseQr } from "../../src/link/qrlink";
import type { Ev, Hello } from "../../src/link/protocol";
import { answerMessage } from "../../src/native/approvalKey";
import { Rig, waitFor } from "./rig";
import { SoftApprovalKey } from "./softkey";

let rig: Rig;
beforeAll(async () => {
  rig = await Rig.start();
}, 600_000); // the first run compiles the relay and the link
afterAll(async () => {
  await rig?.stop();
});

async function pairPhone(name: string) {
  const qr = parseQr(`https://phone.invalid/#${await rig.qrFragment()}`, { allowLocalWs: true });
  if (!qr.ok) throw new Error("the QR link did not parse");
  const key = rawStaticKey(randomSecret());
  const approval = new SoftApprovalKey();
  let phoneCode = "";
  const done = pair(qr.link, name, key, await approval.create(), { onCode: (c) => (phoneCode = c) }, { WS: NodeWS });
  // The computer shows the same name and the same code.
  let shown: Record<string, any> = {};
  await waitFor("the pairing request on the computer", async () => {
    shown = await rig.control({ cmd: "pair_status" });
    return shown.state === "request";
  });
  expect(shown.name).toBe(name);
  expect(shown.code).toBe(phoneCode);
  expect(phoneCode).toMatch(/^\d{4}$/);
  // Nothing is stored before Allow.
  expect((await rig.control({ cmd: "phones" })).phones).toHaveLength(0);
  expect(await rig.allow(phoneCode)).toBe(true);
  const paired = await done;
  return { qr: qr.link, key, paired, approval };
}

function connect(p: Awaited<ReturnType<typeof pairPhone>>, over: Partial<ConstructorParameters<typeof LinkClient>[0]> = {}) {
  const states: ConnState[] = [];
  const events: Ev[] = [];
  let hello: Hello | null = null;
  const client = new LinkClient(
    { relay: p.qr.relay, room: p.paired.room, computerKey: p.qr.computerKey, key: p.key, WS: NodeWS, ...over },
    { onState: (s) => states.push(s), onHello: (h) => (hello = h), onEvent: (e) => events.push(e) },
  );
  client.start();
  return { client, states, events, hello: () => hello };
}

describe("the phone app against the real link and relay", () => {
  it("pairs, connects with IK, sends an allowed request, and a refused one stays refused", async () => {
    const phone = await pairPhone("Pixel 8");
    expect(phone.paired.name).toBe("Test PC");
    expect(phone.paired.level).toBe("view_and_approve");
    const stored = (await rig.control({ cmd: "phones" })).phones;
    expect(stored).toHaveLength(1);
    expect(stored[0].name).toBe("Pixel 8");

    const c = connect(phone);
    await waitFor("the connection to go live", () => c.client.state === "live");
    expect(c.hello()?.name).toBe("Test PC");
    expect(c.hello()?.level).toBe("view_and_approve");

    // An allowed request reaches agentd, stamped with the phone's name.
    const asked = await c.client.request({ type: "ask", text: "make my timetable" });
    expect(asked.ok).toBe(true);
    if (asked.ok) expect(asked.res.type).toBe("needs_approval");
    const reached = rig.agentd.phoneRequests().filter((r) => r.request.type === "ask");
    expect(reached).toHaveLength(1);
    expect(reached[0]!.from).toBe("Pixel 8");
    expect(reached[0]!.request.text).toBe("make my timetable");

    // The question arrives as an event; answering it closes it.
    await waitFor("the question event", () => c.events.some((e) => e.type === "question"));
    const q = c.events.find((e) => e.type === "question");
    if (q?.type !== "question") throw new Error("no question");
    expect(q.data.summary).toBe("Delete 5 files?");
    // An approve whose signature covers a different question is refused, and never reaches agentd.
    const room = phone.paired.room;
    const other = "00000000-0000-4000-8000-000000000000";
    const wrongId = await phone.approval.sign(answerMessage(room, other, true), "x");
    const wrongAnswer = await phone.approval.sign(answerMessage(room, q.data.id, false), "x");
    const seenBefore = rig.agentd.seen.length;
    for (const bad of [wrongId, wrongAnswer]) {
      if (!bad.ok) throw new Error("the rig key did not sign");
      const refused = await c.client.request({ type: "approve", id: q.data.id, sig: bad.sig });
      expect(refused.ok).toBe(false);
      if (!refused.ok) expect(refused.why).toBe("That answer couldn't be checked. Try again.");
    }
    expect(rig.agentd.seen.length).toBe(seenBefore);
    expect(c.events.some((e) => e.type === "question_closed")).toBe(false);

    // The right signature goes through.
    const good = await phone.approval.sign(answerMessage(room, q.data.id, true), "Delete 5 files?");
    if (!good.ok) throw new Error("the rig key did not sign");
    const ok = await c.client.request({ type: "approve", id: q.data.id, sig: good.sig });
    expect(ok.ok).toBe(true);
    expect(rig.agentd.phoneRequests().some((r) => r.request.type === "approve" && r.request.id === q.data.id)).toBe(true);
    await waitFor("the question to close", () => c.events.some((e) => e.type === "question_closed"));

    // A request that is not on the allow-list is refused, and never reaches agentd.
    const before = rig.agentd.seen.length;
    for (const type of ["set_tier", "set_cloud_key", "Ask", "ask ", "invoke", "undo", "look", "on_behalf"]) {
      const r = await c.client.request({ type, text: "x", id: "x" } as never);
      expect({ type, ok: r.ok }).toEqual({ type, ok: false });
      if (!r.ok) expect(r.why).toBe("That isn't something a phone can do.");
    }
    expect(rig.agentd.seen.length).toBe(before);
    expect(rig.agentd.phoneRequests().some((r) => ["set_tier", "set_cloud_key", "Ask", "ask ", "invoke", "undo", "look", "on_behalf"].includes(r.request.type))).toBe(false);

    // A picture comes back.
    const shot = await c.client.request({ type: "snapshot" });
    expect(shot.ok && shot.res.type === "snapshot").toBe(true);

    // The person lowers this phone to view-only: the same connection is now refused task requests.
    const id = stored[0].id as string;
    expect((await rig.control({ cmd: "set_level", id, level: "view_only" })).ok).toBe(true);
    const denied = await c.client.request({ type: "ask", text: "again" });
    expect(denied.ok).toBe(false);
    if (!denied.ok) expect(denied.why).toBe("This phone can only look, not change anything.");
    expect((await c.client.request({ type: "status" })).ok).toBe(true);

    // Removing the phone: the app is told, and nothing it sends is answered.
    expect(await rig.remove(id)).toBe(true);
    await waitFor("the removed state", () => c.client.state === "removed");
    expect(c.states.at(-1)).toBe("removed");
    c.client.stop();

    // A fresh connection by the removed phone gets no reply at all.
    const again = connect(phone, { replyMs: 600, unreachableAfter: 1, backoff: [60_000] });
    await waitFor("the unreachable state", () => again.client.state === "unreachable");
    expect(again.hello()).toBeNull();
    again.client.stop();
  });

  it("shows a connected phone a question raised on the computer by itself", async () => {
    // agentd's question ids are UUIDs; the link skips an event it can't read,
    // so the pretend agentd refuses to send any other id (the e2e rig once did).
    expect(() => rig.agentd.emit({ type: "question", data: { id: "e2e-question", summary: "x", expires_in_secs: 600 } })).toThrow(/UUIDs/);

    const phone = await pairPhone("Pixel 9");
    const c = connect(phone);
    await waitFor("the connection to go live", () => c.client.state === "live");
    // A round trip after the subscribe the client sends on connect: the link now forwards events.
    expect((await c.client.request({ type: "status" })).ok).toBe(true);

    const q = rig.agentd.raise({ summary: "Empty the bin?", details: ["12 files"], approve_label: "Empty", where: "device" });
    await waitFor("the raised question", () => c.events.some((e) => e.type === "question" && e.data.id === q.id));
    const ev = c.events.find((e) => e.type === "question" && e.data.id === q.id);
    if (ev?.type !== "question") throw new Error("no question");
    expect(ev.data.summary).toBe("Empty the bin?");
    expect(ev.data.details).toEqual(["12 files"]);
    expect(ev.data.where).toBe("device");
    c.client.stop();
    const id = (await rig.control({ cmd: "phones" })).phones.find((p: { name: string }) => p.name === "Pixel 9").id as string;
    expect(await rig.remove(id)).toBe(true);
  });

  it("refuses a pairing with the wrong secret and never stores the phone", async () => {
    const qr = parseQr(`https://phone.invalid/#${await rig.qrFragment()}`, { allowLocalWs: true });
    if (!qr.ok) throw new Error("bad qr");
    const bad = { ...qr.link, secret: qr.link.secret.map((b) => (b + 1) % 256) };
    const key = rawStaticKey(randomSecret());
    // With the wrong secret, message 3 fails on the computer: it never shows a request.
    const attempt = pair(bad, "Intruder", key, await new SoftApprovalKey().create(), { onCode: () => {} }, { allowMs: 1500, WS: NodeWS });
    await expect(attempt).rejects.toMatchObject({ reason: "denied" });
    expect((await rig.control({ cmd: "pair_status" })).state).not.toBe("request");
    expect((await rig.control({ cmd: "phones" })).phones).toHaveLength(0);
    await rig.control({ cmd: "pair_cancel" });
  });
});
