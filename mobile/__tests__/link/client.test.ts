import { LinkClient, type ConnState } from "../../src/link/client";
import type { Incoming } from "../../src/link/protocol";
import { rawStaticKey } from "../../src/noise/noise";

// A LinkClient that is already live over a stand-in channel; connect() is
// replaced so nothing touches the network.
function live() {
  const connect = jest.spyOn(LinkClient.prototype as unknown as { connect(): Promise<void> }, "connect").mockImplementation(async () => {});
  const states: ConnState[] = [];
  const c = new LinkClient(
    { relay: "wss://relay.example", room: "00".repeat(16), computerKey: new Uint8Array(32), key: rawStaticKey(new Uint8Array(32).fill(1)) },
    { onState: (s) => states.push(s), onHello() {}, onEvent() {} },
  );
  const sent: { id: number; req: { type: string } }[] = [];
  let reply: Incoming | null = null;
  const chan = {
    send: jest.fn((m: { id: number; req: { type: string } }) => sent.push(m)),
    close: jest.fn(),
    open: jest.fn(() => reply),
  };
  const inner = c as unknown as { chan: unknown; state: ConnState; onBytes(ch: unknown, b: Uint8Array): void };
  inner.chan = chan;
  inner.state = "live";
  /** The computer answers request `id`. */
  const answer = (id: number) => {
    reply = { kind: "res", id, res: { type: "status", data: { protocol: 1 } } } as Incoming;
    inner.onBytes(chan, new Uint8Array(1));
  };
  return { c, chan, sent, states, connect, answer };
}

beforeEach(() => jest.useFakeTimers());
afterEach(() => {
  jest.useRealTimers();
  jest.restoreAllMocks();
});

describe("coming back after a while away", () => {
  it("asks for the status, and reconnects at once when no answer comes in 5 s", async () => {
    const { c, chan, sent, states, connect } = live();
    c.nudge(31_000);
    expect(sent).toEqual([{ id: 1, req: { type: "status" } }]);
    await jest.advanceTimersByTimeAsync(4_900);
    expect(connect).not.toHaveBeenCalled();
    await jest.advanceTimersByTimeAsync(200);
    expect(chan.close).toHaveBeenCalled();
    expect(states).toEqual(["offline"]);
    expect(connect).toHaveBeenCalledTimes(1);
  });

  it("keeps the connection when the computer answers", async () => {
    const { c, chan, sent, states, connect, answer } = live();
    c.nudge(60_000);
    answer(sent[0]!.id);
    await jest.advanceTimersByTimeAsync(10_000);
    expect(chan.close).not.toHaveBeenCalled();
    expect(states).toEqual([]);
    expect(connect).not.toHaveBeenCalled();
    expect(c.state).toBe("live");
  });

  it("doesn't check after a short time away, or twice at once", async () => {
    const { c, sent } = live();
    c.nudge(0);
    c.nudge(30_000);
    expect(sent).toEqual([]);
    c.nudge(40_000);
    c.nudge(40_000);
    expect(sent).toHaveLength(1);
  });

  it("an offline client connects now, however long it was away", () => {
    const { c, connect } = live();
    (c as unknown as { state: ConnState }).state = "offline";
    c.nudge(0);
    expect(connect).toHaveBeenCalledTimes(1);
  });

  it("does nothing after a stop that came while it waited", async () => {
    const { c, connect } = live();
    c.nudge(31_000);
    c.stop();
    await jest.advanceTimersByTimeAsync(6_000);
    expect(connect).not.toHaveBeenCalled();
  });
});
