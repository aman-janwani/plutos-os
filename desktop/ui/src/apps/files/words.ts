// How Files says errors and sizes, wherever it shows one.

/** An error in the host's own words. */
export const words = (e: unknown): string => (e instanceof Error ? e.message : String(e));

export function fmtSize(n: number): string {
  if (n < 1000) return `${n} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let v = n;
  let u = -1;
  do {
    v /= 1000;
    u += 1;
  } while (v >= 1000 && u < units.length - 1);
  return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[u]}`;
}
