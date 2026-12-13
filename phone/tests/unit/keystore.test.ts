import "fake-indexeddb/auto";
import { beforeEach, describe, expect, it } from "vitest";
import { x25519 } from "@noble/curves/ed25519.js";
import { createIdentity, forgetPairing, loadPairing, savePairing, staticKeyOf, type PairingRecord } from "../../src/link/keystore";

async function record(): Promise<PairingRecord> {
  return {
    version: 1,
    identity: await createIdentity(),
    computerKey: new Uint8Array(32).fill(7),
    room: "ab".repeat(16),
    relay: "wss://relay.example",
    computerName: "PC",
    level: "view_and_approve",
    pairedAt: 1,
  };
}

describe("the phone's key and pairing record", () => {
  beforeEach(async () => {
    await forgetPairing();
  });

  it("makes a non-extractable key and keeps it across a reload", async () => {
    const rec = await record();
    expect(rec.identity.kind).toBe("webcrypto");
    if (rec.identity.kind !== "webcrypto") return;
    expect(rec.identity.privateKey.extractable).toBe(false);
    await expect(crypto.subtle.exportKey("raw", rec.identity.privateKey)).rejects.toThrow();
    await savePairing(rec);
    const back = await loadPairing();
    expect(back?.computerName).toBe("PC");
    expect(back?.identity.publicKey).toEqual(rec.identity.publicKey);
    // The stored key still works for Diffie-Hellman after the round trip.
    const peer = x25519.keygen();
    const mine = await staticKeyOf(back!.identity).dh(peer.publicKey);
    expect(mine).toEqual(x25519.getSharedSecret(peer.secretKey, back!.identity.publicKey));
  });

  it("falls back to a wrapped key where WebCrypto has no X25519", async () => {
    const real = crypto.subtle.generateKey.bind(crypto.subtle);
    const spy = (alg: unknown, ...rest: unknown[]) =>
      (alg as { name: string }).name === "X25519" ? Promise.reject(new Error("no X25519")) : (real as (...a: unknown[]) => unknown)(alg, ...rest);
    Object.defineProperty(crypto.subtle, "generateKey", { value: spy, configurable: true });
    let rec: PairingRecord;
    try {
      rec = await record();
    } finally {
      Object.defineProperty(crypto.subtle, "generateKey", { value: real, configurable: true });
    }
    expect(rec.identity.kind).toBe("wrapped");
    if (rec.identity.kind !== "wrapped") return;
    expect(rec.identity.wrappingKey.extractable).toBe(false);
    await savePairing(rec);
    const back = await loadPairing();
    const peer = x25519.keygen();
    const shared = await staticKeyOf(back!.identity).dh(peer.publicKey);
    expect(shared).toEqual(x25519.getSharedSecret(peer.secretKey, back!.identity.publicKey));
    // Nothing in the stored record is the raw secret.
    const wrapped = new Uint8Array((back!.identity as { wrapped: ArrayBuffer }).wrapped);
    expect(wrapped.length).toBe(32 + 16);
  });

  it("forgets everything", async () => {
    await savePairing(await record());
    await forgetPairing();
    expect(await loadPairing()).toBeNull();
  });
});
