// The colour roles (src/lib/tokens.css): every pair of text and surface is
// readable, the design's values are exactly these, and no stylesheet still
// uses a name from the old look.
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { expect, test } from "@playwright/test";

const SRC = join(resolve(import.meta.dirname, ".."), "src");
const TOKENS = readFileSync(join(SRC, "lib/tokens.css"), "utf8");
const HC = readFileSync(join(SRC, "lib/hc.css"), "utf8");

const VALUES = {
  page: "#FFFFFF",
  ink: "#12151C",
  quiet: "#666D7C",
  "soft-fill": "#F5F6F8",
  "chosen-fill": "#E7EEFC",
  hairline: "#E8EAEF",
  brand: "#1F4FC4",
  "brand-on-dark": "#8FB0FF",
  ground: "#0E1116",
  "surface-dark": "#181C24",
  "hairline-dark": "#262C37",
  "on-dark": "#F2F4F8",
  "quiet-on-dark": "#9AA3B2",
  "quiet-on-glass": "#C8CED9",
  "field-line": "#6B7485",
  working: "#178A6C",
  "working-on-dark": "#7BDCC0",
  "needs-you": "#E5484D",
  "needs-you-on-dark": "#FF8E88",
} as const;
type Role = keyof typeof VALUES;

const value = (css: string, name: string) => new RegExp(`--${name}:\\s*(#[0-9A-Fa-f]{6})\\s*;`).exec(css)?.[1]?.toUpperCase();
const luminance = (hex: string) => {
  const [r, g, b] = [1, 3, 5]
    .map((i) => Number.parseInt(hex.slice(i, i + 2), 16) / 255)
    .map((v) => (v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
};
const ratio = (a: string, b: string) => {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x);
  return (hi! + 0.05) / (lo! + 0.05);
};

test("the roles have the design's values", () => {
  for (const [name, want] of Object.entries(VALUES)) expect(value(TOKENS, name), `--${name}`).toBe(want);
});

test("every text pair is readable", () => {
  const v = (r: Role) => value(TOKENS, r)!;
  const text: [Role, Role][] = [
    ["ink", "page"],
    ["quiet", "page"],
    ["brand", "page"],
    ["quiet", "soft-fill"],
    ["ink", "chosen-fill"],
    ["brand", "chosen-fill"],
    ["page", "brand"],
    ["ink", "brand-on-dark"],
    ...(["on-dark", "quiet-on-dark", "brand-on-dark", "working-on-dark", "needs-you-on-dark"] as const).flatMap(
      (fg): [Role, Role][] => [
        [fg, "ground"],
        [fg, "surface-dark"],
      ],
    ),
  ];
  for (const [fg, bg] of text) expect(ratio(v(fg), v(bg)), `${fg} on ${bg}`).toBeGreaterThanOrEqual(4.5);
  // Dots beside words, not text.
  for (const dot of ["working", "needs-you"] as const) expect(ratio(v(dot), v("page")), dot).toBeGreaterThanOrEqual(3);
});

/** `top` at `alpha` over `under`, as the page draws it. */
const over = (top: string, alpha: number, under: string) =>
  `#${[1, 3, 5]
    .map((i) => Math.round(Number.parseInt(top.slice(i, i + 2), 16) * alpha + Number.parseInt(under.slice(i, i + 2), 16) * (1 - alpha)))
    .map((v) => v.toString(16).padStart(2, "0"))
    .join("")}`;
const ON_GLASS = ["on-dark", "quiet-on-glass", "brand-on-dark", "working-on-dark", "needs-you-on-dark"] as const;

for (const bar of ["dock", "menubar"]) {
  test(`${bar}: words and marks are readable over the brightest wallpaper`, () => {
    const css = readFileSync(join(SRC, `surfaces/${bar}/${bar}.css`), "utf8");
    const tint = Number(/\.glass::after \{[^}]*var\(--ground\) (\d+)%/.exec(css)![1]) / 100;
    const glass = over(VALUES.ground, tint, "#FFFFFF");
    for (const fg of ON_GLASS) expect(ratio(VALUES[fg], glass), fg).toBeGreaterThanOrEqual(4.5);
  });
}

test("launchpad: white words are readable on its tint over the brightest wallpaper, and on high contrast's solid surface", () => {
  const css = readFileSync(join(SRC, "surfaces/appsgrid/appsgrid.css"), "utf8");
  const m = /--launch-tint:\s*rgba\((\d+),\s*(\d+),\s*(\d+),\s*([\d.]+)\)/.exec(css)!;
  const navy = `#${[m[1], m[2], m[3]].map((v) => Number(v).toString(16).padStart(2, "0")).join("")}`;
  const tint = over(navy, Number(m[4]), "#FFFFFF");
  // The words on the tint are white (--page), as the board draws them.
  expect(/--on-tint:\s*var\(--page\)/.test(css)).toBe(true);
  expect(ratio(VALUES.page, tint), "white on the tint over white").toBeGreaterThanOrEqual(4.5);
  // High contrast: no tint, a solid surface, and 7:1.
  expect(/\[data-hc\] \.apps \{\s*background: var\(--ground\);/.test(css)).toBe(true);
  expect(ratio(VALUES.page, VALUES.ground), "white on high contrast's ground").toBeGreaterThanOrEqual(7);
});

test("panels you can see through: words are readable over a white window, on a lit row too", () => {
  const tint = Number(/--tint-opacity:\s*([\d.]+)/.exec(TOKENS)![1]);
  const row = over("#FFFFFF", 0.12, over(VALUES["surface-dark"], tint, "#FFFFFF"));
  for (const fg of ["on-dark", "quiet-on-glass"] as const) expect(ratio(VALUES[fg], row), fg).toBeGreaterThanOrEqual(4.5);
  // --quiet-on-dark is only for solid ground.
  const seeThrough = readdirSync(join(SRC, "surfaces"), { recursive: true, encoding: "utf8" }).filter((f) => f.endsWith(".css"));
  const wrong = seeThrough.filter((f) => {
    const css = readFileSync(join(SRC, "surfaces", f), "utf8");
    return css.includes("--tint-opacity") && css.includes("var(--quiet-on-dark)");
  });
  expect(wrong).toEqual([]);
});

test("high contrast: quiet text reaches 7:1, on white and on every dark surface", () => {
  const quiet = value(HC, "quiet");
  expect(quiet).toBeDefined();
  expect(ratio(quiet!, "#FFFFFF")).toBeGreaterThanOrEqual(7);
  const onDark = value(HC, "quiet-on-dark");
  expect(onDark).toBeDefined();
  for (const bg of ["ground", "surface-dark", "hairline-dark"] as const) expect(ratio(onDark!, VALUES[bg]), bg).toBeGreaterThanOrEqual(7);
});

test("no stylesheet or component uses a name from the old look", () => {
  const files = (dir: string): string[] =>
    readdirSync(dir).flatMap((n) => {
      const p = join(dir, n);
      return statSync(p).isDirectory() ? files(p) : /\.(css|tsx?)$/.test(n) ? [p] : [];
    });
  const old = /var\(--(rust|rust-light|rust-deep|coral|sky|peach|mist|haze|moon|heart-ice|boot-black|grey)\b/;
  const left = files(SRC).flatMap((f) =>
    readFileSync(f, "utf8")
      .split("\n")
      .flatMap((l, i) => (old.test(l) ? [`${f.slice(SRC.length + 1)}:${i + 1}`] : [])),
  );
  expect(left).toEqual([]);
});
