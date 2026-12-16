// The QR's link: https://<pwa host>/#v=1&r=<room>&k=<computer key>&s=<secret>&u=<relay>
// Everything after `#` stays in the browser.
import { unhex } from "./bytes";

export interface QrLink {
  room: Uint8Array; // 16 bytes
  computerKey: Uint8Array; // 32 bytes
  secret: Uint8Array; // 32 bytes
  relay: string; // wss://, or ws:// to this machine in debug builds
}

export type QrError = "none" | "unreadable" | "newer";

function unpct(s: string): string | null {
  try {
    return decodeURIComponent(s);
  } catch {
    return null;
  }
}

export interface QrOptions {
  /** Debug builds only: also accept ws:// to 127.0.0.1 or localhost (any port). */
  allowLocalWs?: boolean;
}

/** The relay address as a WebSocket address, or null if it is not an allowed one. */
export function relayUrl(u: string, opts: QrOptions = {}): string | null {
  let url: URL;
  try {
    url = new URL(u);
  } catch {
    return null;
  }
  if (url.username || url.password || url.hash) return null;
  const local = url.hostname === "127.0.0.1" || url.hostname === "localhost";
  // Accepting https:/http: and mapping them to wss/ws is intentional, carried over from #56.
  let scheme: "ws" | "wss";
  if (url.protocol === "https:" || url.protocol === "wss:") {
    scheme = "wss";
  } else if ((url.protocol === "http:" || url.protocol === "ws:") && opts.allowLocalWs && local) {
    scheme = "ws";
  } else {
    return null;
  }
  const rest = url.toString().slice(url.protocol.length);
  return `${scheme}:${rest}`.replace(/\/+$/, "");
}

/** `text` is the whole scanned text (a URL); a bare fragment works too. */
export function parseQr(text: string, opts: QrOptions = {}): { ok: true; link: QrLink } | { ok: false; error: QrError } {
  const hash = text.indexOf("#");
  const f = hash >= 0 ? text.slice(hash + 1) : text;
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
  const relay = relayUrl(get("u") ?? "", opts);
  if (!room || !computerKey || !secret || !relay) return { ok: false, error: "unreadable" };
  return { ok: true, link: { room, computerKey, secret, relay } };
}
