// Pairing refuses a computer that only speaks protocol 1.
import { pair } from "../../src/link/pairing";
import { rawStaticKey, randomSecret } from "../../src/noise/noise";
import type { QrLink } from "../../src/link/qrlink";

jest.mock("../../src/link/room", () => {
  const actual = jest.requireActual("../../src/link/room");
  const sock = { send: jest.fn(), next: jest.fn(async () => new Uint8Array(0)), close: jest.fn() };
  return { ...actual, RoomSocket: { open: jest.fn(async () => sock) } };
});
jest.mock("../../src/link/frame", () => {
  const actual = jest.requireActual("../../src/link/frame");
  return { ...actual, parseFrame: () => ({ type: "handshake", step: 2, noise: new Uint8Array(1) }) };
});
let mockHello: unknown = { v: 1, name: "Old PC" };
let mockRaw: string | null = null;
jest.mock("../../src/noise/noise", () => {
  const actual = jest.requireActual("../../src/noise/noise");
  class FakeHandshake {
    remoteStatic = new Uint8Array(32).fill(7);
    handshakeHash = new Uint8Array(32);
    async writeMessage() {
      return new Uint8Array(48);
    }
    async readMessage() {
      return new TextEncoder().encode(mockRaw ?? JSON.stringify(mockHello));
    }
    split() {
      return {};
    }
  }
  return { ...actual, Handshake: FakeHandshake };
});

const qr: QrLink = { relay: "wss://r", room: new Uint8Array(16), computerKey: new Uint8Array(32).fill(7), secret: new Uint8Array(32) } as unknown as QrLink;

it("a computer whose hello says v 1 is told to update", async () => {
  await expect(pair(qr, "Pixel", rawStaticKey(randomSecret()), "AA==", { onCode: () => {} })).rejects.toMatchObject({
    reason: "older",
    message: "Update Plutos on your computer",
  });
});

it("a hello that isn't JSON is a protocol error, not a pass", async () => {
  mockRaw = "not json";
  await expect(pair(qr, "Pixel", rawStaticKey(randomSecret()), "AA==", { onCode: () => {} })).rejects.toMatchObject({ reason: "protocol" });
  mockRaw = null;
});

it("an already-cancelled pairing stops once the socket opens", async () => {
  const c = new AbortController();
  c.abort();
  await expect(pair(qr, "Pixel", rawStaticKey(randomSecret()), "AA==", { onCode: () => {}, signal: c.signal })).rejects.toMatchObject({ reason: "closed" });
});
