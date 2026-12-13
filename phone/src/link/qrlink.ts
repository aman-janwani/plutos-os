// The QR's link: https://<pwa host>/#v=1&r=<room>&k=<computer key>&s=<secret>&u=<relay>
// Everything after `#` stays in the browser.
import { unhex } from "./bytes";

export interface QrLink {
  room: Uint8Array; // 16 bytes
  computerKey: Uint8Array; // 32 bytes
  secret: Uint8Array; // 32 bytes
  relay: string; // ws:// or wss://
}

export type QrError = "none" | "unreadable" | "newer";

function unpct(s: string): string | null {
  try {
    return decodeURIComponent(s);
  } catch {
    return null;
  }
}

/** The relay address as a WebSocket address, or null if it is not one. */
export function relayUrl(u: string): string | null {
  let url: URL;
  try {
    url = new URL(u);
  } catch {
    return null;
  }
  const scheme = { "ws:": "ws:", "wss:": "wss:", "http:": "ws:", "https:": "wss:" }[url.protocol];
  if (!scheme || url.username || url.password || url.hash) return null;
  url.protocol = scheme;
  return url.toString().replace(/\/+$/, "");
}

export function parseQr(fragment: string): { ok: true; link: QrLink } | { ok: false; error: QrError } {
  const f = fragment.startsWith("#") ? fragment.slice(1) : fragment;
  if (!f) return { ok: false, error: "none" };
  const get = (k: string): string | null => {
    for (const kv of f.split("&")) {
      const i = kv.indexOf("=");
      if (i > 0 && kv.slice(0, i) === k) return unpct(kv.slice(i + 1));
    }
    return null;
  };
  const v = get("v");
  if (v === null) return { ok: false, error: "unreadable" };
  if (v !== "1") return { ok: false, error: Number(v) > 1 ? "newer" : "unreadable" };
  const room = unhex(get("r"), 16);
  const computerKey = unhex(get("k"), 32);
  const secret = unhex(get("s"), 32);
  const relay = relayUrl(get("u") ?? "");
  if (!room || !computerKey || !secret || !relay) return { ok: false, error: "unreadable" };
  return { ok: true, link: { room, computerKey, secret, relay } };
}
