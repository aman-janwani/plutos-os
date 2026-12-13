// The proof that the phone app's Noise code and the real pikko-link agree:
// pair with a real pikko-linkd through a real plutos-relay (tag v0.1.0), then
// send an allowed request and see it reach (a pretend) agentd, send a
// forbidden one and see it refused, answer a question, and get removed.
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { createIdentity, staticKeyOf } from "../../src/link/keystore";
import { LinkClient, type ConnState } from "../../src/link/client";
import { pair } from "../../src/link/pairing";
import { parseQr } from "../../src/link/qrlink";
import type { Ev, Hello } from "../../src/link/protocol";
import { Rig, waitFor } from "./rig";

let rig: Rig;
beforeAll(async () => {
  rig = await Rig.start();
});
afterAll(async () => {
  await rig?.stop();
});

async function pairPhone(name: string) {
  const info = await rig.control({ cmd: "pair_start" });
  expect(info.ok, JSON.stringify(info)).toBe(true);
  const qr = parseQr(new URL(`https://phone.invalid/#${info.fragment}`).hash);
  if (!qr.ok) throw new Error("the QR link did not parse");
  const identity = await createIdentity();
  const key = staticKeyOf(identity);
  let phoneCode = "";
  const done = pair(qr.link, name, key, { onCode: (c) => (phoneCode = c) });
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
  expect((await rig.control({ cmd: "pair_allow", code: phoneCode })).ok).toBe(true);
  const paired = await done;
  return { qr: qr.link, key, paired };
}

function connect(p: Awaited<ReturnType<typeof pairPhone>>, over: Partial<ConstructorParameters<typeof LinkClient>[0]> = {}) {
  const states: ConnState[] = [];
  const events: Ev[] = [];
  let hello: Hello | null = null;
  const client = new LinkClient(
    { relay: p.qr.relay, room: p.paired.room, computerKey: p.qr.computerKey, key: p.key, ...over },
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
    const ok = await c.client.request({ type: "approve", id: q.data.id });
    expect(ok.ok).toBe(true);
    await waitFor("the question to close", () => c.events.some((e) => e.type === "question_closed"));

    // A request that is not on the allow-list is refused, and never reaches agentd.
    const before = rig.agentd.seen.length;
    for (const type of ["set_tier", "set_cloud_key", "Ask", "ask ", "invoke", "undo", "look", "on_behalf"]) {
      const r = await c.client.request({ type, text: "x", id: "x" } as never);
      expect(r.ok, type).toBe(false);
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
    expect((await rig.control({ cmd: "remove", id })).ok).toBe(true);
    await waitFor("the removed state", () => c.client.state === "removed");
    expect(c.states.at(-1)).toBe("removed");
    c.client.stop();

    // A fresh connection by the removed phone gets no reply at all.
    const again = connect(phone, { replyMs: 600, unreachableAfter: 1, backoff: [60_000] });
    await waitFor("the unreachable state", () => again.client.state === "unreachable");
    expect(again.hello()).toBeNull();
    again.client.stop();
  });

  it("refuses a pairing with the wrong secret and never stores the phone", async () => {
    const info = await rig.control({ cmd: "pair_start" });
    const qr = parseQr(new URL(`https://phone.invalid/#${info.fragment}`).hash);
    if (!qr.ok) throw new Error("bad qr");
    const bad = { ...qr.link, secret: qr.link.secret.map((b) => b ^ 1) };
    const key = staticKeyOf(await createIdentity());
    // With the wrong secret, message 3 fails on the computer: it never shows a request.
    const attempt = pair(bad, "Intruder", key, { onCode: () => {} }, { allowMs: 1500 });
    await expect(attempt).rejects.toMatchObject({ reason: "denied" });
    expect((await rig.control({ cmd: "pair_status" })).state).not.toBe("request");
    expect((await rig.control({ cmd: "phones" })).phones).toHaveLength(0);
    await rig.control({ cmd: "pair_cancel" });
  });
});
