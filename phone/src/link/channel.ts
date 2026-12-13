// The encrypted channel after a handshake: sealing and opening whole JSON
// messages, with the counter `n` on top of Noise's own message counter.
import { type Channel } from "../noise/noise";
import { parseFrame, Reassembler, split, transportFrame } from "./frame";
import { readIncoming, type Incoming } from "./protocol";
import { LinkError, type RoomSocket } from "./room";

export class SecureChannel {
  private nOut = 0;
  private lastIn = 0;
  private readonly reasm = new Reassembler();
  /** Messages the counter rule refused (a replay or a repeat). */
  refusedCount = 0;

  constructor(
    readonly socket: RoomSocket,
    private readonly chan: Channel,
  ) {}

  /** Sends an application message; the counter is added here. */
  send(message: Record<string, unknown>) {
    this.nOut += 1;
    const bytes = new TextEncoder().encode(JSON.stringify({ ...message, n: this.nOut }));
    for (const piece of split(bytes)) {
      this.socket.send(transportFrame(this.chan.send.encrypt(piece)));
    }
  }

  /**
   * Opens one relay message. Returns the whole application message if this
   * frame completed one, `null` otherwise. Throws if the channel is no
   * longer in step (it must be closed then).
   */
  open(bytes: Uint8Array): Incoming | null {
    const f = parseFrame(bytes);
    if (!f || f.type !== "transport") return null;
    const plain = this.chan.recv.decrypt(f.cipher);
    const j = this.reasm.push(plain);
    if (j.kind === "bad") throw new LinkError("protocol", "The computer sent something this phone can't read.");
    if (j.kind === "more") return null;
    let v: unknown;
    try {
      v = JSON.parse(new TextDecoder().decode(j.bytes));
    } catch {
      throw new LinkError("protocol", "The computer sent something this phone can't read.");
    }
    const n = (v as { n?: unknown } | null)?.n;
    if (typeof n !== "number" || n <= this.lastIn) {
      this.refusedCount += 1;
      return null;
    }
    this.lastIn = n;
    return readIncoming(v);
  }

  /** Reads the next whole message, waiting up to `ms`. */
  async receive(ms: number): Promise<Incoming> {
    const end = Date.now() + ms;
    for (;;) {
      const m = this.open(await this.socket.next(Math.max(1, end - Date.now())));
      if (m) return m;
    }
  }

  close() {
    this.socket.close();
  }
}
