import { describe, expect, it } from "vitest";
import { readIncoming, REQUEST_TYPES } from "../../src/link/protocol";

describe("reading the computer's messages", () => {
  it("reads hello, paired, res, refused and events", () => {
    expect(readIncoming({ n: 1, hello: { protocol: 1, name: "PC", level: "view_only" } })).toEqual({
      kind: "hello",
      hello: { protocol: 1, name: "PC", level: "view_only" },
    });
    expect(readIncoming({ n: 1, paired: { protocol: 1, name: "PC", room: "ab", level: "view_and_approve" } }).kind).toBe("paired");
    expect(readIncoming({ n: 2, id: 4, res: { type: "done", data: { message: "ok" } } })).toMatchObject({ kind: "res", id: 4 });
    expect(readIncoming({ n: 3, id: 5, refused: "No." })).toEqual({ kind: "refused", id: 5, why: "No." });
    expect(readIncoming({ n: 3, id: null, refused: "No." })).toEqual({ kind: "refused", id: null, why: "No." });
    expect(readIncoming({ n: 4, ev: { type: "revoked" } })).toEqual({ kind: "ev", ev: { type: "revoked" } });
  });
  it("never guesses at an unknown shape", () => {
    for (const v of [null, 4, "x", [], {}, { n: 1, hello: 3 }, { n: 1, res: {} }, { id: 1, res: 5 }, { ev: {} }]) {
      expect(readIncoming(v).kind).toBe("unknown");
    }
  });
  it("the request list is the ten allow-listed names", () => {
    expect([...REQUEST_TYPES].sort()).toEqual(["approve", "ask", "decline", "do", "history", "pending", "snapshot", "status", "stop", "subscribe"]);
  });
});
