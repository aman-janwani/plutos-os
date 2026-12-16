// The phone's pairing, kept in the iOS Keychain / Android Keystore. One JSON
// item, readable only while the phone is unlocked, never leaving the device
// (no backups, no iCloud), with no biometric prompt on it.
import * as Keychain from "react-native-keychain";
import { rawStaticKey, type StaticKey } from "../noise/noise";
import { fromBase64 } from "./bytes";

export type Level = "view_only" | "view_and_approve";

export interface PairingRecord {
  version: 2;
  linkKey: string; // base64 of the 32-byte X25519 private key
  approvalKey: string; // base64 of the 65-byte public point; "" until it is made
  computerKey: string; // base64, 32 bytes
  room: string; // hex
  relay: string;
  computerName: string;
  level: Level;
  pairedAt: number;
}

const SERVICE = "org.plutos.phone.pairing";
const USERNAME = "pairing";

export async function loadPairing(): Promise<PairingRecord | null> {
  let password: string;
  try {
    const item = await Keychain.getGenericPassword({ service: SERVICE });
    if (!item) return null;
    password = item.password;
  } catch {
    // The Keychain or Keystore could not be read just now (it may be locked, or
    // busy): no pairing this time, but keep the item. Only an item that was read
    // and is broken is removed, below.
    return null;
  }
  try {
    const rec = JSON.parse(password) as PairingRecord;
    if (rec && typeof rec === "object" && rec.version === 2) return rec;
  } catch {
    // fall through: a broken item is removed
  }
  await forgetQuietly();
  return null;
}

async function forgetQuietly(): Promise<void> {
  try {
    await forgetPairing();
  } catch {
    // nothing more can be done; the caller still gets null
  }
}

export async function savePairing(rec: PairingRecord): Promise<void> {
  await Keychain.setGenericPassword(USERNAME, JSON.stringify(rec), {
    service: SERVICE,
    accessible: Keychain.ACCESSIBLE.WHEN_UNLOCKED_THIS_DEVICE_ONLY,
    storage: Keychain.STORAGE_TYPE.AES_GCM_NO_AUTH,
  });
}

export async function forgetPairing(): Promise<void> {
  await Keychain.resetGenericPassword({ service: SERVICE });
}

export function staticKeyOf(rec: Pick<PairingRecord, "linkKey">): StaticKey {
  const secret = fromBase64(rec.linkKey);
  if (!secret || secret.length !== 32) throw new Error("stored link key is not 32 bytes");
  return rawStaticKey(secret);
}
