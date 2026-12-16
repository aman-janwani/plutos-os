import { NativeModules } from "react-native";
import { answerMessage, approvalKey } from "../../src/native/approvalKey";

type Native = { create: jest.Mock; sign: jest.Mock; remove: jest.Mock };

function nativeRejecting(code: string): Error {
  return Object.assign(new Error("native said no"), { code });
}

let native: Native;
beforeEach(() => {
  native = { create: jest.fn(), sign: jest.fn(), remove: jest.fn(async () => null) };
  (NativeModules as Record<string, unknown>).ApprovalKey = native;
});
afterEach(() => {
  delete (NativeModules as Record<string, unknown>).ApprovalKey;
});

describe("answerMessage", () => {
  test("approve", () => {
    expect(answerMessage("aa11", "6f1c…", true)).toBe("plutos-answer:v2:aa11:6f1c…:approve");
  });
  test("decline", () => {
    expect(answerMessage("aa11", "6f1c…", false)).toBe("plutos-answer:v2:aa11:6f1c…:decline");
  });
});

describe("sign", () => {
  test("passes the message and reason through and returns the signature", async () => {
    native.sign.mockResolvedValue("MEUCIQ==");
    await expect(approvalKey.sign("plutos-answer:v2:aa11:q1:approve", "Approve: Delete 5 files?")).resolves.toEqual({
      ok: true,
      sig: "MEUCIQ==",
    });
    expect(native.sign).toHaveBeenCalledWith("plutos-answer:v2:aa11:q1:approve", "Approve: Delete 5 files?");
  });

  test.each([
    ["E_CANCELLED", "cancelled"],
    ["E_INVALIDATED", "invalidated"],
    ["E_OTHER", "unavailable"],
    ["E_SOMETHING_NEW", "unavailable"],
  ])("a native %s rejection is %s", async (code, error) => {
    native.sign.mockRejectedValue(nativeRejecting(code));
    await expect(approvalKey.sign("m", "r")).resolves.toEqual({ ok: false, error });
  });

  test("a phone without the native module is unavailable", async () => {
    delete (NativeModules as Record<string, unknown>).ApprovalKey;
    await expect(approvalKey.sign("m", "r")).resolves.toEqual({ ok: false, error: "unavailable" });
  });
});

describe("create", () => {
  test("returns the public point", async () => {
    native.create.mockResolvedValue("BA==");
    await expect(approvalKey.create()).resolves.toBe("BA==");
  });

  test.each([
    ["E_CANCELLED", "cancelled"],
    ["E_INVALIDATED", "invalidated"],
    ["E_OTHER", "unavailable"],
  ])("a native %s rejection throws with error %s", async (code, error) => {
    native.create.mockRejectedValue(nativeRejecting(code));
    await expect(approvalKey.create()).rejects.toMatchObject({ error });
  });

  test("a phone without the native module throws unavailable", async () => {
    delete (NativeModules as Record<string, unknown>).ApprovalKey;
    await expect(approvalKey.create()).rejects.toMatchObject({ error: "unavailable" });
  });
});

describe("remove", () => {
  test("asks the native module", async () => {
    await approvalKey.remove();
    expect(native.remove).toHaveBeenCalled();
  });

  test("does nothing without the native module", async () => {
    delete (NativeModules as Record<string, unknown>).ApprovalKey;
    await expect(approvalKey.remove()).resolves.toBeUndefined();
  });
});
