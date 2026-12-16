// One WebSocket to one relay room: binary messages in a queue, the relay's
// text hints (untrusted) on the side.
import { hex } from "./bytes";

export class LinkError extends Error {
  constructor(
    readonly reason: "network" | "no-reply" | "closed" | "timeout" | "protocol" | "wrong-computer" | "newer" | "older" | "denied",
    message: string,
  ) {
    super(message);
    this.name = "LinkError";
  }
}

type WebSocketCtor = typeof WebSocket;

export class RoomSocket {
  /** The relay's last hint, "peer-joined" or "peer-left": never trusted. */
  hint: string | null = null;
  closed = false;
  onBinary: ((b: Uint8Array) => void) | null = null;
  onClose: (() => void) | null = null;
  private queue: Uint8Array[] = [];
  private waiter: { resolve: (b: Uint8Array) => void; reject: (e: LinkError) => void; timer: ReturnType<typeof setTimeout> } | null = null;

  private constructor(private readonly ws: WebSocket) {
    ws.binaryType = "arraybuffer";
    ws.onmessage = (e: MessageEvent) => {
      if (typeof e.data === "string") {
        this.hint = e.data;
        return;
      }
      const b = new Uint8Array(e.data as ArrayBuffer);
      if (this.onBinary) this.onBinary(b);
      else if (this.waiter) this.settle((w) => w.resolve(b));
      else this.queue.push(b);
    };
    ws.onclose = () => {
      this.closed = true;
      this.settle((w) => w.reject(new LinkError("closed", "The connection closed.")));
      this.onClose?.();
    };
  }

  private settle(f: (w: NonNullable<RoomSocket["waiter"]>) => void) {
    const w = this.waiter;
    if (!w) return;
    this.waiter = null;
    clearTimeout(w.timer);
    f(w);
  }

  static open(relay: string, room: Uint8Array, opts: { WS?: WebSocketCtor; timeoutMs?: number } = {}): Promise<RoomSocket> {
    const WS = opts.WS ?? globalThis.WebSocket;
    return new Promise((resolve, reject) => {
      let ws: WebSocket;
      try {
        ws = new WS(`${relay.replace(/\/+$/, "")}/r/${hex(room)}`);
      } catch {
        reject(new LinkError("network", "That relay address isn't valid."));
        return;
      }
      const timer = setTimeout(() => {
        ws.close();
        reject(new LinkError("network", "The relay didn't answer."));
      }, opts.timeoutMs ?? 10_000);
      ws.onopen = () => {
        clearTimeout(timer);
        resolve(new RoomSocket(ws));
      };
      ws.onerror = () => {
        clearTimeout(timer);
        reject(new LinkError("network", "Couldn't reach the relay."));
      };
      ws.onclose = () => {
        clearTimeout(timer);
        reject(new LinkError("network", "Couldn't reach the relay."));
      };
    });
  }

  send(bytes: Uint8Array) {
    if (this.closed) throw new LinkError("closed", "The connection closed.");
    this.ws.send(bytes as BufferSource);
  }

  /** The next binary message, or a LinkError on close or after `ms`. */
  next(ms: number): Promise<Uint8Array> {
    const q = this.queue.shift();
    if (q) return Promise.resolve(q);
    if (this.closed) return Promise.reject(new LinkError("closed", "The connection closed."));
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => this.settle((w) => w.reject(new LinkError("no-reply", "No answer."))), ms);
      this.waiter = { resolve, reject, timer };
    });
  }

  /** Switches to push delivery, handing over anything already queued. */
  listen(f: (b: Uint8Array) => void, onClose: () => void) {
    this.onBinary = f;
    this.onClose = onClose;
    for (const b of this.queue.splice(0)) f(b);
    if (this.closed) onClose();
  }

  close() {
    this.onBinary = null;
    this.onClose = null;
    this.closed = true;
    try {
      this.ws.close();
    } catch {
      // Already closed.
    }
  }
}
