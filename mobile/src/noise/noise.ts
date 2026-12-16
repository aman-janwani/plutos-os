// The Noise Protocol Framework (revision 34), just the part the phone link
// needs: the patterns XXpsk3 and IK with 25519, ChaChaPoly and BLAKE2s.
//
// No primitive is written here. X25519, ChaCha20-Poly1305, BLAKE2s and HMAC
// come from the audited @noble packages; this file is the state machine from
// the specification (sections 5 and 7), about 200 lines, and is proven
// against pikko-link's `snow` implementation by tests/interop.
//
// One difference from a textbook version: the static key is an object that
// can answer "DH with this public key" without handing over its secret, so a
// non-extractable WebCrypto key can be the phone's identity.
import { chacha20poly1305 } from "@noble/ciphers/chacha.js";
import { x25519 } from "@noble/curves/ed25519.js";
import { blake2s } from "@noble/hashes/blake2.js";
import { hmac } from "@noble/hashes/hmac.js";

export const XXPSK3 = "Noise_XXpsk3_25519_ChaChaPoly_BLAKE2s";
export const IK = "Noise_IK_25519_ChaChaPoly_BLAKE2s";

const HASHLEN = 32;
const EMPTY = new Uint8Array(0);

/** A private key that can do Diffie-Hellman without being read. */
export interface StaticKey {
  readonly publicKey: Uint8Array;
  dh(remotePublic: Uint8Array): Promise<Uint8Array>;
}

/** A static key held as raw bytes (tests, and the wrapped-key fallback). */
export function rawStaticKey(secret: Uint8Array): StaticKey {
  const copy = Uint8Array.from(secret);
  return {
    publicKey: x25519.getPublicKey(copy),
    dh: async (pub) => x25519.getSharedSecret(copy, pub),
  };
}

export function randomSecret(): Uint8Array {
  return x25519.utils.randomSecretKey();
}

const hash = (data: Uint8Array) => blake2s(data, { dkLen: HASHLEN });
const mac = (key: Uint8Array, data: Uint8Array) => hmac(blake2s, key, data);

function concat(...parts: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

/** Noise's HKDF: 2 or 3 outputs. */
function hkdf(ck: Uint8Array, ikm: Uint8Array, outputs: 2 | 3): Uint8Array[] {
  const temp = mac(ck, ikm);
  const o1 = mac(temp, Uint8Array.of(1));
  const o2 = mac(temp, concat(o1, Uint8Array.of(2)));
  if (outputs === 2) return [o1, o2];
  return [o1, o2, mac(temp, concat(o2, Uint8Array.of(3)))];
}

function nonce(n: bigint): Uint8Array {
  const out = new Uint8Array(12);
  new DataView(out.buffer).setBigUint64(4, n, true);
  return out;
}

export class NoiseError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "NoiseError";
  }
}

/** One direction of the finished channel. */
export class CipherState {
  private n = 0n;
  constructor(private readonly k: Uint8Array) {}

  encrypt(plain: Uint8Array, ad: Uint8Array = EMPTY): Uint8Array {
    const out = chacha20poly1305(this.k, nonce(this.n), ad).encrypt(plain);
    this.n += 1n;
    return out;
  }

  /** Throws on a changed, replayed, dropped-before or reordered message. */
  decrypt(cipher: Uint8Array, ad: Uint8Array = EMPTY): Uint8Array {
    let out: Uint8Array;
    try {
      out = chacha20poly1305(this.k, nonce(this.n), ad).decrypt(cipher);
    } catch {
      throw new NoiseError("A message could not be decrypted.");
    }
    this.n += 1n;
    return out;
  }
}

export interface Channel {
  send: CipherState;
  recv: CipherState;
}

type Token = "e" | "s" | "ee" | "es" | "se" | "ss" | "psk";

interface Pattern {
  name: string;
  /** The responder's static key is known to the initiator beforehand. */
  preResponderStatic: boolean;
  psk: boolean;
  /** Messages alternate, initiator first. */
  messages: Token[][];
}

const PATTERNS: Record<string, Pattern> = {
  [XXPSK3]: {
    name: XXPSK3,
    preResponderStatic: false,
    psk: true,
    messages: [["e"], ["e", "ee", "s", "es"], ["s", "se", "psk"]],
  },
  [IK]: {
    name: IK,
    preResponderStatic: true,
    psk: false,
    messages: [
      ["e", "es", "s", "ss"],
      ["e", "ee", "se"],
    ],
  },
};

export interface HandshakeOptions {
  /** The phone is always the initiator. */
  s: StaticKey;
  prologue: Uint8Array;
  /** IK: the computer's public key. */
  rs?: Uint8Array;
  /** XXpsk3: the 32-byte secret from the QR. */
  psk?: Uint8Array;
  /** Tests only: a fixed ephemeral secret. */
  ephemeralForTesting?: Uint8Array;
}

/** The phone's (initiator's) side of a handshake. */
export class Handshake {
  private readonly pattern: Pattern;
  private h: Uint8Array;
  private ck: Uint8Array;
  private k: Uint8Array | null = null;
  private n = 0n;
  private e: Uint8Array | null = null; // our ephemeral secret
  private re: Uint8Array | null = null; // their ephemeral public
  private rs: Uint8Array | null;
  private step = 0;
  private readonly s: StaticKey;
  private readonly psk: Uint8Array | null;
  private readonly fixedE: Uint8Array | null;

  constructor(patternName: string, opts: HandshakeOptions) {
    const pattern = PATTERNS[patternName];
    if (!pattern) throw new NoiseError("Unknown handshake.");
    this.pattern = pattern;
    this.s = opts.s;
    this.psk = opts.psk ?? null;
    this.fixedE = opts.ephemeralForTesting ?? null;
    this.rs = opts.rs ?? null;
    if (pattern.psk && this.psk?.length !== 32) throw new NoiseError("The pairing secret must be 32 bytes.");
    if (pattern.preResponderStatic && this.rs?.length !== 32) throw new NoiseError("The computer's key must be 32 bytes.");
    const name = new TextEncoder().encode(pattern.name);
    this.h = name.length <= HASHLEN ? concat(name, new Uint8Array(HASHLEN - name.length)) : hash(name);
    this.ck = this.h;
    this.mixHash(opts.prologue);
    if (pattern.preResponderStatic) this.mixHash(this.rs as Uint8Array);
  }

  private mixHash(data: Uint8Array) {
    this.h = hash(concat(this.h, data));
  }

  private mixKey(ikm: Uint8Array) {
    const [ck, k] = hkdf(this.ck, ikm, 2) as [Uint8Array, Uint8Array];
    this.ck = ck;
    this.k = k;
    this.n = 0n;
  }

  private mixKeyAndHash(ikm: Uint8Array) {
    const [ck, th, k] = hkdf(this.ck, ikm, 3) as [Uint8Array, Uint8Array, Uint8Array];
    this.ck = ck;
    this.mixHash(th);
    this.k = k;
    this.n = 0n;
  }

  private encryptAndHash(plain: Uint8Array): Uint8Array {
    if (!this.k) {
      this.mixHash(plain);
      return plain;
    }
    const c = chacha20poly1305(this.k, nonce(this.n), this.h).encrypt(plain);
    this.n += 1n;
    this.mixHash(c);
    return c;
  }

  private decryptAndHash(cipher: Uint8Array): Uint8Array {
    if (!this.k) {
      this.mixHash(cipher);
      return cipher;
    }
    let plain: Uint8Array;
    try {
      plain = chacha20poly1305(this.k, nonce(this.n), this.h).decrypt(cipher);
    } catch {
      throw new NoiseError("The handshake failed.");
    }
    this.n += 1n;
    this.mixHash(cipher);
    return plain;
  }

  private ownTurn(): boolean {
    return this.step % 2 === 0;
  }

  get finished(): boolean {
    return this.step >= this.pattern.messages.length;
  }

  /** The handshake hash, for the compare code. Only meaningful once finished. */
  get handshakeHash(): Uint8Array {
    return this.h;
  }

  get remoteStatic(): Uint8Array | null {
    return this.rs;
  }

  private async dh(token: "ee" | "es" | "se" | "ss"): Promise<Uint8Array> {
    // We are the initiator: es = DH(e, rs), se = DH(s, re).
    if (token === "ee") return x25519.getSharedSecret(this.need(this.e), this.need(this.re));
    if (token === "es") return x25519.getSharedSecret(this.need(this.e), this.need(this.rs));
    if (token === "se") return this.s.dh(this.need(this.re));
    return this.s.dh(this.need(this.rs));
  }

  private need(v: Uint8Array | null): Uint8Array {
    if (!v) throw new NoiseError("The handshake is out of order.");
    return v;
  }

  /** Writes the next message (ours to send) with `payload` inside it. */
  async writeMessage(payload: Uint8Array = EMPTY): Promise<Uint8Array> {
    if (this.finished || !this.ownTurn()) throw new NoiseError("It is not our turn.");
    const parts: Uint8Array[] = [];
    for (const t of this.pattern.messages[this.step] as Token[]) {
      if (t === "e") {
        this.e = this.fixedE ?? x25519.utils.randomSecretKey();
        const pub = x25519.getPublicKey(this.e);
        parts.push(pub);
        this.mixHash(pub);
        if (this.pattern.psk) this.mixKey(pub);
      } else if (t === "s") {
        parts.push(this.encryptAndHash(this.s.publicKey));
      } else if (t === "psk") {
        this.mixKeyAndHash(this.need(this.psk));
      } else {
        this.mixKey(await this.dh(t));
      }
    }
    parts.push(this.encryptAndHash(payload));
    this.step += 1;
    return concat(...parts);
  }

  /** Reads the next message (theirs); returns its payload. */
  async readMessage(message: Uint8Array): Promise<Uint8Array> {
    if (this.finished || this.ownTurn()) throw new NoiseError("It is not their turn.");
    let at = 0;
    const take = (len: number) => {
      if (at + len > message.length) throw new NoiseError("The handshake message is too short.");
      const out = message.subarray(at, at + len);
      at += len;
      return out;
    };
    for (const t of this.pattern.messages[this.step] as Token[]) {
      if (t === "e") {
        this.re = Uint8Array.from(take(32));
        this.mixHash(this.re);
        if (this.pattern.psk) this.mixKey(this.re);
      } else if (t === "s") {
        const c = take(this.k ? 32 + 16 : 32);
        this.rs = Uint8Array.from(this.decryptAndHash(c));
      } else if (t === "psk") {
        this.mixKeyAndHash(this.need(this.psk));
      } else {
        this.mixKey(await this.dh(t));
      }
    }
    const payload = this.decryptAndHash(message.subarray(at));
    this.step += 1;
    return Uint8Array.from(payload);
  }

  /** The finished handshake's two directions: send is ours. */
  split(): Channel {
    if (!this.finished) throw new NoiseError("The handshake is not finished.");
    const [k1, k2] = hkdf(this.ck, EMPTY, 2) as [Uint8Array, Uint8Array];
    // Initiator sends with the first key.
    return { send: new CipherState(k1), recv: new CipherState(k2) };
  }
}

/** The 4-digit code both screens show (see the pairing record, section 3). */
export function compareCode(handshakeHash: Uint8Array): string {
  const n = new DataView(handshakeHash.buffer, handshakeHash.byteOffset, 4).getUint32(0, false);
  return String(n % 10_000).padStart(4, "0");
}

/** The prologue: `pikko-link/1` and the 16 room-id bytes. */
export function prologue(room: Uint8Array): Uint8Array {
  return concat(new TextEncoder().encode("pikko-link/1"), room);
}
