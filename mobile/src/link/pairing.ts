// Pairing (pairing and key record, section 3): the phone, as the initiator,
// runs the XXpsk3 handshake through the relay with the QR's secret, shows
// the compare code, and waits for the person to tap Allow on the computer.
import { Handshake, XXPSK3, compareCode, prologue, type StaticKey } from "../noise/noise";
import { SecureChannel } from "./channel";
import { handshakeFrame, KIND_PAIR, parseFrame } from "./frame";
import type { Paired } from "./protocol";
import type { QrLink } from "./qrlink";
import { LinkError, RoomSocket } from "./room";

export const PROTOCOL = 2;

export interface PairOptions {
  WS?: typeof WebSocket;
  /** How long to wait for the computer's first reply. */
  replyMs?: number;
  /** How long to wait for Allow after the code is shown (the computer waits 2 minutes). */
  allowMs?: number;
}

export interface PairingHooks {
  /** Called with the code and the computer's own name, once the handshake is done. */
  onCode(code: string, computerName: string): void;
  signal?: AbortSignal;
}

/** The name phones are shown as: at most 40 printable characters. */
export function cleanName(s: string): string {
  // eslint-disable-next-line no-control-regex
  const t = s.replace(/[\u0000-\u001f\u007f]/g, " ").replace(/\s+/g, " ").trim();
  return Array.from(t).slice(0, 40).join("") || "My phone";
}

export async function pair(
  qr: QrLink,
  phoneName: string,
  key: StaticKey,
  /** Base64 of the phone's 65-byte approval public key. */
  approvalPublic: string,
  hooks: PairingHooks,
  opts: PairOptions = {},
): Promise<Paired> {
  const sock = await RoomSocket.open(qr.relay, qr.room, { WS: opts.WS });
  const abort = () => sock.close();
  hooks.signal?.addEventListener("abort", abort);
  if (hooks.signal?.aborted) {
    sock.close();
    throw new LinkError("closed", "Pairing was cancelled.");
  }
  try {
    const hs = new Handshake(XXPSK3, { s: key, psk: qr.secret, prologue: prologue(qr.room) });
    sock.send(handshakeFrame(KIND_PAIR, 1, await hs.writeMessage()));
    let reply: Uint8Array;
    try {
      reply = await sock.next(opts.replyMs ?? 10_000);
    } catch (e) {
      if (hooks.signal?.aborted) throw new LinkError("closed", "Pairing was cancelled.");
      throw e instanceof LinkError && e.reason === "no-reply"
        ? new LinkError("no-reply", "The computer didn't answer. The code may have expired.")
        : e;
    }
    const f = parseFrame(reply);
    if (!f || f.type !== "handshake" || f.step !== 2) throw new LinkError("protocol", "The computer answered with something unexpected.");
    const hello = await hs.readMessage(f.noise).catch(() => {
      throw new LinkError("protocol", "The computer's answer didn't check out.");
    });
    // The computer's key must be the one in the QR.
    const rs = hs.remoteStatic;
    if (!rs || rs.length !== 32 || !rs.every((b, i) => b === qr.computerKey[i])) {
      throw new LinkError("wrong-computer", "This isn't the computer in the QR.");
    }
    let computerName = "Your computer";
    let p: { v?: number; name?: string };
    try {
      p = JSON.parse(new TextDecoder().decode(hello)) as { v?: number; name?: string };
      if (p === null || typeof p !== "object") throw new Error("not an object");
    } catch {
      throw new LinkError("protocol", "The computer's answer didn't check out.");
    }
    if (typeof p.name === "string" && p.name) computerName = p.name;
    if (typeof p.v === "number" && p.v > PROTOCOL) throw new LinkError("newer", "This computer needs a newer version of the phone app.");
    // A computer that doesn't know protocol 2 can't check this phone's answers.
    if (typeof p.v !== "number" || p.v < 2) throw new LinkError("older", "Update Plutos on your computer");
    const name = cleanName(phoneName);
    sock.send(handshakeFrame(KIND_PAIR, 3, await hs.writeMessage(new TextEncoder().encode(JSON.stringify({ v: PROTOCOL, name, approval_key: approvalPublic })))));
    const code = compareCode(hs.handshakeHash);
    const chan = new SecureChannel(sock, hs.split());
    hooks.onCode(code, computerName);
    // Nothing is stored on the computer, and nothing answers, until Allow.
    try {
      const m = await chan.receive(opts.allowMs ?? 125_000);
      if (m.kind === "paired") return m.paired;
      throw new LinkError("denied", "The computer didn't allow this phone.");
    } catch (e) {
      if (hooks.signal?.aborted) throw new LinkError("closed", "Pairing was cancelled.");
      if (e instanceof LinkError && (e.reason === "closed" || e.reason === "no-reply")) {
        throw new LinkError("denied", "The computer didn't allow this phone.");
      }
      throw e;
    }
  } finally {
    hooks.signal?.removeEventListener("abort", abort);
    sock.close();
  }
}
