import { parseQr, relayUrl } from "../../src/link/qrlink";

const room = "00112233445566778899aabbccddeeff";
const key = "a".repeat(64);
const secret = "b".repeat(64);
const ok = (u = "wss%3A%2F%2Frelay.example") => `#v=1&r=${room}&k=${key}&s=${secret}&u=${u}`;

describe("the QR link", () => {
  it("reads every field", () => {
    const r = parseQr(ok());
    expect(r.ok).toBe(true);
    if (r.ok) {
      expect(r.link.room).toHaveLength(16);
      expect(r.link.computerKey).toHaveLength(32);
      expect(r.link.secret[0]).toBe(0xbb);
      expect(r.link.relay).toBe("wss://relay.example");
    }
  });
  it("takes a relay address that is not percent-encoded, with or without the leading #", () => {
    const r = parseQr(ok("ws://127.0.0.1:8080").slice(1), { allowLocalWs: true });
    expect(r.ok && r.link.relay).toBe("ws://127.0.0.1:8080");
  });
  it("says nothing was there, a newer link, or unreadable", () => {
    expect(parseQr("")).toEqual({ ok: false, error: "none" });
    expect(parseQr("#")).toEqual({ ok: false, error: "none" });
    expect(parseQr(ok().replace("v=1", "v=2"))).toEqual({ ok: false, error: "newer" });
    expect(parseQr(ok().replace(room, "zz"))).toEqual({ ok: false, error: "unreadable" });
    expect(parseQr(ok().replace(secret, "b".repeat(62)))).toEqual({ ok: false, error: "unreadable" });
    expect(parseQr("#v=1&r=1")).toEqual({ ok: false, error: "unreadable" });
  });
  it("only accepts WebSocket-like relay addresses without credentials", () => {
    expect(relayUrl("https://relay.example/")).toBe("wss://relay.example");
    expect(relayUrl("http://localhost:1", { allowLocalWs: true })).toBe("ws://localhost:1");
    expect(relayUrl("http://localhost:1")).toBeNull();
    expect(relayUrl("ftp://x")).toBeNull();
    expect(relayUrl("wss://user:pw@x")).toBeNull();
    expect(relayUrl("not a url")).toBeNull();
    expect(parseQr(ok("javascript%3Aalert(1)")).ok).toBe(false);
  });
  it("takes the whole scanned URL and finds the fragment itself", () => {
    const frag = ok();
    const r = parseQr(`https://plutos.example/pair${frag}`);
    expect(r.ok).toBe(true);
    const bare = parseQr(frag);
    expect(r).toEqual(bare);
  });
  it("accepts wss:// always and ws:// to the local machine only when allowed", () => {
    const bad = ok("ws%3A%2F%2Frelay.example");
    expect(parseQr(bad)).toEqual({ ok: false, error: "unreadable" });
    expect(parseQr(bad, { allowLocalWs: true })).toEqual({ ok: false, error: "unreadable" });
    const local = ok("ws%3A%2F%2F127.0.0.1%3A9000");
    expect(parseQr(local)).toEqual({ ok: false, error: "unreadable" });
    const r = parseQr(local, { allowLocalWs: true });
    expect(r.ok && r.link.relay).toBe("ws://127.0.0.1:9000");
    expect(parseQr(ok("ws%3A%2F%2Flocalhost%3A1"), { allowLocalWs: true }).ok).toBe(true);
    expect(parseQr(ok("ws%3A%2F%2F127.0.0.1.evil.example"), { allowLocalWs: true }).ok).toBe(false);
  });
});
