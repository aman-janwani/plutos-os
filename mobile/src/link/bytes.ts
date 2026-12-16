export function hex(b: Uint8Array): string {
  let s = "";
  for (const v of b) s += v.toString(16).padStart(2, "0");
  return s;
}

/** Hex to bytes; `null` for anything that is not exactly `len` bytes of hex. */
export function unhex(s: string | undefined | null, len: number): Uint8Array | null {
  if (!s || s.length !== len * 2 || !/^[0-9a-fA-F]+$/.test(s)) return null;
  const out = new Uint8Array(len);
  for (let i = 0; i < len; i++) out[i] = parseInt(s.slice(i * 2, i * 2 + 2), 16);
  return out;
}

export function concat(...parts: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}

const B64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

export function toBase64(b: Uint8Array): string {
  let s = "";
  for (let i = 0; i < b.length; i += 3) {
    // Three bytes make a 24-bit number, read back as four 6-bit digits.
    const n = (b[i] ?? 0) * 65536 + (b[i + 1] ?? 0) * 256 + (b[i + 2] ?? 0);
    s += B64[Math.floor(n / 262144)] + B64[Math.floor(n / 4096) % 64];
    s += i + 1 < b.length ? B64[Math.floor(n / 64) % 64] : "=";
    s += i + 2 < b.length ? B64[n % 64] : "=";
  }
  return s;
}

/** Standard base64 to bytes; `null` for anything malformed. */
export function fromBase64(s: string): Uint8Array | null {
  if (s.length % 4 !== 0 || !/^[A-Za-z0-9+/]*={0,2}$/.test(s)) return null;
  const pad = s.endsWith("==") ? 2 : s.endsWith("=") ? 1 : 0;
  const out = new Uint8Array((s.length / 4) * 3 - pad);
  let at = 0;
  for (let i = 0; i < s.length; i += 4) {
    let n = 0;
    for (let j = 0; j < 4; j++) n = n * 64 + (s[i + j] === "=" ? 0 : B64.indexOf(s[i + j] ?? ""));
    if (at < out.length) out[at++] = Math.floor(n / 65536) % 256;
    if (at < out.length) out[at++] = Math.floor(n / 256) % 256;
    if (at < out.length) out[at++] = n % 256;
  }
  return out;
}
