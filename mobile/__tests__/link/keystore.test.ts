const mockStore = new Map<string, { username: string; password: string }>();

jest.mock("react-native-keychain", () => ({
  ACCESSIBLE: { WHEN_UNLOCKED_THIS_DEVICE_ONLY: "AccessibleWhenUnlockedThisDeviceOnly" },
  STORAGE_TYPE: { AES_GCM_NO_AUTH: "KeystoreAESGCM_NoAuth" },
  setGenericPassword: jest.fn(async (username: string, password: string, o: { service: string }) => {
    mockStore.set(o.service, { username, password });
    return { service: o.service, storage: "x" };
  }),
  getGenericPassword: jest.fn(async (o: { service: string }) => mockStore.get(o.service) ?? false),
  resetGenericPassword: jest.fn(async (o: { service: string }) => mockStore.delete(o.service)),
}));

import * as Keychain from "react-native-keychain";
import { forgetPairing, loadPairing, savePairing, staticKeyOf, type PairingRecord } from "../../src/link/keystore";
import { toBase64 } from "../../src/link/bytes";

const SERVICE = "org.plutos.phone.pairing";
const rec: PairingRecord = {
  version: 2,
  linkKey: toBase64(new Uint8Array(32).fill(7)),
  approvalKey: toBase64(new Uint8Array(65).fill(4)),
  computerKey: toBase64(new Uint8Array(32).fill(9)),
  room: "ab".repeat(16),
  relay: "wss://relay.example/ws",
  computerName: "Desk",
  level: "view_and_approve",
  pairedAt: 1765800000000,
};

beforeEach(() => {
  mockStore.clear();
  jest.clearAllMocks();
});

test("save then load returns an equal record", async () => {
  await savePairing(rec);
  expect(await loadPairing()).toEqual(rec);
});

test("forgetPairing makes load return null", async () => {
  await savePairing(rec);
  await forgetPairing();
  expect(await loadPairing()).toBeNull();
});

test("load with no item returns null", async () => {
  expect(await loadPairing()).toBeNull();
});

test("broken JSON returns null and removes the item", async () => {
  mockStore.set(SERVICE, { username: "pairing", password: "{nope" });
  expect(await loadPairing()).toBeNull();
  expect(mockStore.has(SERVICE)).toBe(false);
});

test("wrong version returns null and removes the item", async () => {
  mockStore.set(SERVICE, { username: "pairing", password: JSON.stringify({ ...rec, version: 1 }) });
  expect(await loadPairing()).toBeNull();
  expect(mockStore.has(SERVICE)).toBe(false);
});

test("an empty approvalKey is accepted", async () => {
  await savePairing({ ...rec, approvalKey: "" });
  expect((await loadPairing())?.approvalKey).toBe("");
});

test("saved with this-device-only, no-auth storage", async () => {
  await savePairing(rec);
  expect(Keychain.setGenericPassword).toHaveBeenCalledWith(
    expect.any(String),
    expect.any(String),
    expect.objectContaining({
      service: SERVICE,
      accessible: "AccessibleWhenUnlockedThisDeviceOnly",
      storage: "KeystoreAESGCM_NoAuth",
    }),
  );
  const opts = (Keychain.setGenericPassword as jest.Mock).mock.calls[0][2];
  expect(opts.accessControl).toBeUndefined();
});

test("staticKeyOf yields a 32-byte public key", () => {
  const k = staticKeyOf(rec);
  expect(k.publicKey.length).toBe(32);
});

test("load returns null, and keeps the item, when the Keychain read rejects", async () => {
  await savePairing(rec);
  (Keychain.getGenericPassword as jest.Mock).mockRejectedValueOnce(new Error("decrypt failed"));
  await expect(loadPairing()).resolves.toBeNull();
  expect(Keychain.resetGenericPassword).not.toHaveBeenCalled();
  expect(mockStore.has(SERVICE)).toBe(true);
  // A later read that works still finds the pairing.
  expect(await loadPairing()).toEqual(rec);
});

test("load returns null when the cleanup also rejects", async () => {
  mockStore.set(SERVICE, { username: "pairing", password: "{nope" });
  (Keychain.resetGenericPassword as jest.Mock).mockRejectedValueOnce(new Error("reset failed"));
  await expect(loadPairing()).resolves.toBeNull();
  (Keychain.getGenericPassword as jest.Mock).mockRejectedValueOnce(new Error("decrypt failed"));
  await expect(loadPairing()).resolves.toBeNull();
});

test("a stored item that is not an object is removed", async () => {
  mockStore.set(SERVICE, { username: "pairing", password: "null" });
  expect(await loadPairing()).toBeNull();
  expect(mockStore.has(SERVICE)).toBe(false);
});
