import { describe, expect, it } from "vitest";
import { handshakeFrame, KIND_IK, MAX_MESSAGE, parseFrame, PIECE, Reassembler, split, transportFrame } from "../../src/link/frame";

describe("frames", () => {
  it("round-trips a handshake frame", () => {
    const f = parseFrame(handshakeFrame(KIND_IK, 1, Uint8Array.of(9, 8, 7)));
    expect(f).toMatchObject({ type: "handshake", kind: 1, step: 1 });
    expect(f && f.type === "handshake" && [...f.noise]).toEqual([9, 8, 7]);
  });
  it("round-trips a transport frame and ignores junk", () => {
    const f = parseFrame(transportFrame(Uint8Array.of(1, 2)));
    expect(f?.type).toBe("transport");
    expect(parseFrame(Uint8Array.of(0x07, 1, 2))).toBeNull();
    expect(parseFrame(Uint8Array.of())).toBeNull();
    expect(parseFrame(Uint8Array.of(0x01, 0))).toBeNull();
  });
});

describe("splitting long messages", () => {
  it("keeps a short message in one piece with flag 0", () => {
    const p = split(Uint8Array.of(5, 6));
    expect(p).toHaveLength(1);
    expect([...p[0]!]).toEqual([0, 5, 6]);
  });
  it("splits and rejoins a message of several pieces", () => {
    const msg = new Uint8Array(PIECE * 2 + 17).map((_, i) => i % 251);
    const pieces = split(msg);
    expect(pieces.map((p) => p[0])).toEqual([1, 1, 0]);
    const r = new Reassembler();
    expect(r.push(pieces[0]!).kind).toBe("more");
    expect(r.push(pieces[1]!).kind).toBe("more");
    const done = r.push(pieces[2]!);
    expect(done.kind === "whole" && done.bytes.length).toBe(msg.length);
    expect(done.kind === "whole" && done.bytes.every((b, i) => b === msg[i])).toBe(true);
  });
  it("refuses a bad flag and a message over 1 MiB", () => {
    expect(new Reassembler().push(Uint8Array.of(2, 1)).kind).toBe("bad");
    expect(new Reassembler().push(Uint8Array.of()).kind).toBe("bad");
    const r = new Reassembler();
    const big = new Uint8Array(PIECE + 1).fill(1);
    big[0] = 1;
    let last = r.push(big);
    for (let i = 0; i < MAX_MESSAGE / PIECE + 2 && last.kind === "more"; i++) last = r.push(big);
    expect(last.kind).toBe("bad");
  });
});
