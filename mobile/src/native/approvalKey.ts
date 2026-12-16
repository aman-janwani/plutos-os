// The approval key: a hardware-backed P-256 signing key that proves a person was
// at the phone when they answered. The private half lives in the Secure Enclave
// (iOS) or the Android Keystore and never leaves it; every signature needs the
// fingerprint, face or passcode at that moment. The native side is
// ios/Plutos/ApprovalKey.swift and android/.../ApprovalKeyModule.kt.
import { NativeModules } from "react-native";

export type ApprovalError = "cancelled" | "invalidated" | "unavailable";

export interface ApprovalKey {
  /** Base64 of the 65-byte public point; replaces any old key. */
  create(): Promise<string>;
  sign(message: string, reason: string): Promise<{ ok: true; sig: string } | { ok: false; error: ApprovalError }>;
  remove(): Promise<void>;
}

/** What create() throws: the same three outcomes sign() reports. */
export class ApprovalKeyError extends Error {
  constructor(readonly error: ApprovalError) {
    super(`The approval key is ${error}.`);
    this.name = "ApprovalKeyError";
  }
}

interface NativeApprovalKey {
  create(): Promise<string>;
  /** Base64 of a DER ECDSA signature over SHA-256 of the UTF-8 message. */
  sign(message: string, reason: string): Promise<string>;
  remove(): Promise<null | void>;
}

// The native modules reject with exactly these codes.
const CODES: Record<string, ApprovalError> = {
  E_CANCELLED: "cancelled",
  E_INVALIDATED: "invalidated",
  E_OTHER: "unavailable",
};

function errorOf(e: unknown): ApprovalError {
  const code = (e as { code?: unknown } | null)?.code;
  return (typeof code === "string" && CODES[code]) || "unavailable";
}

function native(): NativeApprovalKey | undefined {
  return (NativeModules as { ApprovalKey?: NativeApprovalKey }).ApprovalKey;
}

export const approvalKey: ApprovalKey = {
  async create() {
    const m = native();
    if (!m) throw new ApprovalKeyError("unavailable");
    try {
      return await m.create();
    } catch (e) {
      throw new ApprovalKeyError(errorOf(e));
    }
  },
  async sign(message, reason) {
    const m = native();
    if (!m) return { ok: false, error: "unavailable" };
    try {
      return { ok: true, sig: await m.sign(message, reason) };
    } catch (e) {
      return { ok: false, error: errorOf(e) };
    }
  },
  async remove() {
    await native()?.remove();
  },
};

/** The exact text the approval key signs for one answer. */
export function answerMessage(room: string, id: string, yes: boolean): string {
  return `plutos-answer:v2:${room}:${id}:${yes ? "approve" : "decline"}`;
}
