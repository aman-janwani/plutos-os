// Where the phone keeps its key and the computer it is paired with.
//
// The phone's private key is, in order of preference:
//   "webcrypto": an X25519 CryptoKey made non-extractable, stored in IndexedDB
//                as a key object. Script on the page (and anything that gets
//                into the page) can use it but can never read the bytes.
//   "wrapped":   where the browser has no X25519 in WebCrypto, 32 random bytes
//                sealed with an AES-GCM key that is itself non-extractable,
//                kept beside it. The bytes exist in memory only during a
//                handshake. This is weaker (the page can ask the key to
//                unwrap) and is only the fallback.
// The pairing record holds everything else needed to reconnect; none of it
// is secret except the key above.
import { x25519 } from "@noble/curves/ed25519.js";
import { randomSecret, rawStaticKey, type StaticKey } from "../noise/noise";

export type Level = "view_only" | "view_and_approve";

export type StoredIdentity =
  | { kind: "webcrypto"; publicKey: Uint8Array; privateKey: CryptoKey }
  | { kind: "wrapped"; publicKey: Uint8Array; wrappingKey: CryptoKey; iv: Uint8Array; wrapped: ArrayBuffer };

export interface PairingRecord {
  version: 1;
  identity: StoredIdentity;
  computerKey: Uint8Array;
  room: string; // the session room, hex
  relay: string;
  computerName: string;
  level: Level;
  pairedAt: number;
}

const DB = "plutos-phone";
const STORE = "kv";
const RECORD = "pairing";

function open(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB, 1);
    req.onupgradeneeded = () => req.result.createObjectStore(STORE);
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error("Storage is not available."));
  });
}

async function tx<T>(mode: IDBTransactionMode, f: (s: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const db = await open();
  try {
    return await new Promise<T>((resolve, reject) => {
      const t = db.transaction(STORE, mode);
      const r = f(t.objectStore(STORE));
      t.oncomplete = () => resolve(r.result);
      t.onerror = () => reject(t.error ?? new Error("Storage failed."));
      t.onabort = () => reject(t.error ?? new Error("Storage failed."));
    });
  } finally {
    db.close();
  }
}

export async function loadPairing(): Promise<PairingRecord | null> {
  const v = (await tx("readonly", (s) => s.get(RECORD))) as PairingRecord | undefined;
  return v && v.version === 1 ? v : null;
}

export async function savePairing(rec: PairingRecord): Promise<void> {
  await tx("readwrite", (s) => s.put(rec, RECORD));
}

export async function forgetPairing(): Promise<void> {
  await tx("readwrite", (s) => s.delete(RECORD));
}

/** Makes a key pair: non-extractable WebCrypto where the browser can, else wrapped. */
export async function createIdentity(): Promise<StoredIdentity> {
  const subtle = globalThis.crypto?.subtle;
  if (subtle) {
    try {
      const pair = (await subtle.generateKey({ name: "X25519" }, false, ["deriveBits"])) as CryptoKeyPair;
      const publicKey = new Uint8Array(await subtle.exportKey("raw", pair.publicKey));
      if (publicKey.length === 32) return { kind: "webcrypto", publicKey, privateKey: pair.privateKey };
    } catch {
      // No X25519 in this browser's WebCrypto: use the fallback.
    }
  }
  if (!subtle) throw new Error("This browser can't keep a secure key.");
  const secret = randomSecret();
  const wrappingKey = await subtle.generateKey({ name: "AES-GCM", length: 256 }, false, ["encrypt", "decrypt"]);
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const wrapped = await subtle.encrypt({ name: "AES-GCM", iv: iv as BufferSource }, wrappingKey, secret as BufferSource);
  const publicKey = x25519.getPublicKey(secret);
  secret.fill(0);
  return { kind: "wrapped", publicKey, wrappingKey, iv, wrapped };
}

/** The key as the handshake uses it: DH on request, the secret never handed out. */
export function staticKeyOf(id: StoredIdentity): StaticKey {
  if (id.kind === "webcrypto") {
    return {
      publicKey: id.publicKey,
      dh: async (remote) => {
        const pub = await crypto.subtle.importKey("raw", remote as BufferSource, { name: "X25519" }, true, []);
        const bits = await crypto.subtle.deriveBits({ name: "X25519", public: pub }, id.privateKey, 256);
        return new Uint8Array(bits);
      },
    };
  }
  return {
    publicKey: id.publicKey,
    dh: async (remote) => {
      const secret = new Uint8Array(
        await crypto.subtle.decrypt({ name: "AES-GCM", iv: id.iv as BufferSource }, id.wrappingKey, id.wrapped),
      );
      try {
        return await rawStaticKey(secret).dh(remote);
      } finally {
        secret.fill(0);
      }
    },
  };
}
