// The pairing link as the emulator flow can type it (see e2e/paired.yaml).

/**
 * Maestro types the link one key press at a time, and drops any character it
 * has no key for. So the emulator gets the bare fragment (the app takes one
 * without the address in front), every value decoded (no `%`), and only
 * letters, digits and `=&:/._-`; anything else stops the rig here, loudly,
 * rather than pairing with a mangled link.
 */
export function typeableLink(fragment: string): string {
  const parts = fragment.split("&").map((kv) => {
    const i = kv.indexOf("=");
    if (i <= 0) throw new Error(`unexpected part in the pairing fragment: ${kv}`);
    return `${kv.slice(0, i)}=${decodeURIComponent(kv.slice(i + 1))}`;
  });
  const link = parts.join("&");
  if (!/^[A-Za-z0-9=&:/._-]+$/.test(link)) throw new Error(`the pairing link has characters Maestro can't type: ${link}`);
  return link;
}
