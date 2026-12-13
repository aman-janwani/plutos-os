import { describe, expect, it } from "vitest";
import { compareCode, Handshake, IK, NoiseError, prologue, randomSecret, rawStaticKey, XXPSK3 } from "../../src/noise/noise";

describe("compare code", () => {
  it("is the first four bytes of the hash, big-endian, modulo 10,000, zero-padded", () => {
    expect(compareCode(Uint8Array.of(0, 0, 0, 5, 9, 9))).toBe("0005");
    expect(compareCode(Uint8Array.of(0, 0, 0x27, 0x10))).toBe("0000"); // 10000
    expect(compareCode(Uint8Array.of(0xff, 0xff, 0xff, 0xff))).toBe(String(0xffffffff % 10000).padStart(4, "0"));
  });
});

describe("the handshake guards", () => {
  const s = rawStaticKey(randomSecret());
  const pro = prologue(new Uint8Array(16));
  it("needs a 32-byte pairing secret and computer key", () => {
    expect(() => new Handshake(XXPSK3, { s, prologue: pro })).toThrow(NoiseError);
    expect(() => new Handshake(XXPSK3, { s, prologue: pro, psk: new Uint8Array(31) })).toThrow(NoiseError);
    expect(() => new Handshake(IK, { s, prologue: pro })).toThrow(NoiseError);
    expect(() => new Handshake("Noise_NN_25519_ChaChaPoly_SHA256", { s, prologue: pro })).toThrow(NoiseError);
  });
  it("sends first, and XXpsk3 message 1 is e plus an empty payload tag (the psk modifier keys it): 32 + 16", async () => {
    const hs = new Handshake(XXPSK3, { s, prologue: pro, psk: new Uint8Array(32) });
    await expect(hs.readMessage(new Uint8Array(48))).rejects.toThrow(NoiseError);
    expect((await hs.writeMessage()).length).toBe(48);
    await expect(hs.writeMessage()).rejects.toThrow(NoiseError);
    expect(() => hs.split()).toThrow(NoiseError);
  });
  it("IK message 1 is e, the encrypted static key, and the payload tag: 32 + 48 + 16", async () => {
    const hs = new Handshake(IK, { s, prologue: pro, rs: rawStaticKey(randomSecret()).publicKey });
    expect((await hs.writeMessage()).length).toBe(96);
  });
  it("is deterministic for a fixed ephemeral key", async () => {
    const rs = rawStaticKey(new Uint8Array(32).fill(1)).publicKey;
    const a = new Handshake(IK, { s, prologue: pro, rs, ephemeralForTesting: new Uint8Array(32).fill(3) });
    const b = new Handshake(IK, { s, prologue: pro, rs, ephemeralForTesting: new Uint8Array(32).fill(3) });
    expect(await a.writeMessage()).toEqual(await b.writeMessage());
  });
});
