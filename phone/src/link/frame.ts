// Framing on the relay's WebSocket (link protocol, section 2).
//   handshake: [0x01][kind][step][Noise message]
//   transport: [0x02][Noise ciphertext], whose plaintext is [flag][bytes]
//              (flag 0 = last piece, 1 = more follow)
export const HANDSHAKE = 0x01;
export const TRANSPORT = 0x02;
export const KIND_PAIR = 0x00;
export const KIND_IK = 0x01;
/** The most one piece holds (a Noise message is at most 65,535 bytes). */
export const PIECE = 60_000;
/** The largest whole application message. */
export const MAX_MESSAGE = 1024 * 1024;

export type Frame =
  | { type: "handshake"; kind: number; step: number; noise: Uint8Array }
  | { type: "transport"; cipher: Uint8Array };

export function parseFrame(bytes: Uint8Array): Frame | null {
  if (bytes[0] === HANDSHAKE && bytes.length >= 3) {
    return { type: "handshake", kind: bytes[1] as number, step: bytes[2] as number, noise: bytes.subarray(3) };
  }
  if (bytes[0] === TRANSPORT && bytes.length >= 2) {
    return { type: "transport", cipher: bytes.subarray(1) };
  }
  return null;
}

export function handshakeFrame(kind: number, step: number, noise: Uint8Array): Uint8Array {
  const out = new Uint8Array(noise.length + 3);
  out.set([HANDSHAKE, kind, step]);
  out.set(noise, 3);
  return out;
}

export function transportFrame(cipher: Uint8Array): Uint8Array {
  const out = new Uint8Array(cipher.length + 1);
  out[0] = TRANSPORT;
  out.set(cipher, 1);
  return out;
}

/** Splits one message into plaintext pieces, each `[flag][bytes]`. */
export function split(message: Uint8Array): Uint8Array[] {
  if (message.length === 0) return [Uint8Array.of(0)];
  const out: Uint8Array[] = [];
  for (let at = 0; at < message.length; at += PIECE) {
    const chunk = message.subarray(at, Math.min(at + PIECE, message.length));
    const piece = new Uint8Array(chunk.length + 1);
    piece[0] = at + PIECE < message.length ? 1 : 0;
    piece.set(chunk, 1);
    out.push(piece);
  }
  return out;
}

export type Joined = { kind: "more" } | { kind: "whole"; bytes: Uint8Array } | { kind: "bad" };

/** Joins pieces back into whole messages. */
export class Reassembler {
  private parts: Uint8Array[] = [];
  private size = 0;

  push(piece: Uint8Array): Joined {
    const flag = piece[0];
    if (flag === undefined || flag > 1 || this.size + piece.length - 1 > MAX_MESSAGE) {
      this.parts = [];
      this.size = 0;
      return { kind: "bad" };
    }
    this.parts.push(piece.subarray(1));
    this.size += piece.length - 1;
    if (flag === 1) return { kind: "more" };
    const bytes = new Uint8Array(this.size);
    let at = 0;
    for (const p of this.parts) {
      bytes.set(p, at);
      at += p.length;
    }
    this.parts = [];
    this.size = 0;
    return { kind: "whole", bytes };
  }
}
