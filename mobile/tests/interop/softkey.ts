// A software stand-in for the phone's hardware approval key: the same
// ApprovalKey interface, with a P-256 key held in memory and DER signatures
// over SHA-256 of the UTF-8 message, as the Secure Enclave and Keystore make.
import { p256 } from "@noble/curves/nist.js";
import { toBase64 } from "../../src/link/bytes";
import type { ApprovalKey } from "../../src/native/approvalKey";

export class SoftApprovalKey implements ApprovalKey {
  private secret: Uint8Array | null = null;

  async create(): Promise<string> {
    this.secret = p256.utils.randomSecretKey();
    return toBase64(p256.getPublicKey(this.secret, false));
  }

  async sign(message: string, _reason: string) {
    if (!this.secret) return { ok: false as const, error: "unavailable" as const };
    const sig = p256.sign(new TextEncoder().encode(message), this.secret, { prehash: true, format: "der" });
    return { ok: true as const, sig: toBase64(sig) };
  }

  async remove(): Promise<void> {
    this.secret = null;
  }

  /** For checking the public half round-trips. */
  publicKey(): Uint8Array | null {
    return this.secret ? p256.getPublicKey(this.secret, false) : null;
  }
}

