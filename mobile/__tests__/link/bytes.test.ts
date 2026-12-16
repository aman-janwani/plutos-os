import { fromBase64, toBase64 } from "../../src/link/bytes";

const enc = (s: string) => Uint8Array.from(s, (c) => c.charCodeAt(0));

describe("base64", () => {
  const vectors: [string, string][] = [
    ["", ""],
    ["f", "Zg=="],
    ["fo", "Zm8="],
    ["foo", "Zm9v"],
    ["foob", "Zm9vYg=="],
    ["fooba", "Zm9vYmE="],
    ["foobar", "Zm9vYmFy"],
  ];
  test.each(vectors)("RFC 4648 vector %j", (plain, b64) => {
    expect(toBase64(enc(plain))).toBe(b64);
    expect(fromBase64(b64)).toEqual(enc(plain));
  });

  test("round-trips lengths 0 to 5 and 32 bytes", () => {
    for (const n of [0, 1, 2, 3, 4, 5, 32]) {
      const b = Uint8Array.from({ length: n }, (_, i) => (i * 37 + 250) % 256);
      expect(fromBase64(toBase64(b))).toEqual(b);
    }
  });

  test.each([
    ["bad length", "Zm9"],
    ["illegal character", "Zm9*"],
    ["= in the middle", "Zg==Zm9v"],
    ["A===", "A==="],
  ])("rejects %s", (_n, bad) => {
    expect(fromBase64(bad)).toBeNull();
  });
});
