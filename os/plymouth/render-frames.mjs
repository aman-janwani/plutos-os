#!/usr/bin/env node
// Renders the boot-screen logo build animation as PNG frames, at build time.
//   node render-frames.mjs <outdir>        writes <outdir>/frame-00.png ... frame-NN.png
//   node render-frames.mjs --svg <dir>     writes the SVG frames only (no rsvg-convert)
// The timings, easings and shapes are those of the desktop's logo
// (desktop/ui/src/lib/components/Logo.tsx and logo.css, the 1.5 s build): one
// stroke goes up the stem and round the bowl, the heart beats once, and
// "lutos" rises in, a letter every 60 ms. Needs rsvg-convert (librsvg2-bin);
// the Unbounded font comes from desktop/fonts/unbounded through a throwaway
// fontconfig file. The ground (#0E1116) is the screen's, not drawn.
import { mkdirSync, mkdtempSync, writeFileSync, rmSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

export const FPS = 30;           // frames per second in the sheet (the script plays them at 50 Hz)
export const FRAMES = 48;        // 0 .. 1.567 s: the build ends at 1.5 s, the last frame is the hold
const LIGHT = '#F2F4F8';

// Easings: the shell's tokens, and the pen stroke of logo.css.
const bez = (x1, y1, x2, y2) => (x) => {
  if (x <= 0) return 0;
  if (x >= 1) return 1;
  const cx = 3 * x1, bx = 3 * (x2 - x1) - cx, ax = 1 - cx - bx;
  const cy = 3 * y1, by = 3 * (y2 - y1) - cy, ay = 1 - cy - by;
  let t = x;
  for (let i = 0; i < 8; i++) {
    const e = ((ax * t + bx) * t + cx) * t - x;
    const d = (3 * ax * t + 2 * bx) * t + cx;
    if (Math.abs(e) < 1e-6 || d === 0) break;
    t -= e / d;
  }
  return ((ay * t + by) * t + cy) * t;
};
const ENTER = bez(0.05, 0.7, 0.1, 1);
const LOOP = bez(0.42, 0, 0.58, 1);
const PEN = bez(0.4, 0, 0.1, 1);

// Keyframes: [ms, value, easing to the next key]. The numbers of logo.css (1.5 s * percent).
const track = (keys) => (ms) => {
  if (ms <= keys[0][0]) return keys[0][1];
  for (let i = 0; i < keys.length - 1; i++) {
    const [t0, v0, ease] = keys[i];
    const [t1, v1] = keys[i + 1];
    if (ms <= t1) return v0 + (v1 - v0) * ease((ms - t0) / (t1 - t0));
  }
  return keys[keys.length - 1][1];
};
const pen = track([[0, 0, PEN], [795, 1]]); // how much of the stroke is drawn
const heart = track([[0, 1, LOOP], [795, 1, LOOP], [945, 1.24, LOOP], [1095, 1]]);
const letter = (i) => {
  const t0 = 690 + 60 * i, t1 = 1260 + 60 * i;
  return (ms) => ENTER(Math.min(1, Math.max(0, (ms - t0) / (t1 - t0))));
};

// Layout, in the logo's own units (the p fills a 100x100 box; the letters are
// 120 tall, stand on the line at 78 and start at 97), then scaled and centred.
const W = 440, H = 160, K = 0.8;
const FONT = 120, BASE = 78, X0 = 97;
// Unbounded 500 advances (em/1000) of l u t o s, from the bundled font; tracking -0.035em.
const ADV = [293, 754, 579, 778, 719];
const xs = []; let acc = X0;
for (const a of ADV) { xs.push(acc); acc += ((a - 35) * FONT) / 1000; }
const RIGHT = acc;
const TX = W / 2 - (K * (18 + RIGHT)) / 2; // the p's left edge is at 18
const TY = H / 2 - (K * (98 - 12)) / 2;    // from the top of the l (-12) to the foot of the p (98)

const SHAPE = 'M26 10H54A34 34 0 1 1 38 74V88A10 10 0 0 1 18 88V18A8 8 0 0 1 26 10Z';
const HT = 'M0 10C-14 0-14-12-6-12-2-12 0-9 0-7 0-9 2-12 6-12 14-12 14 0 0 10Z';
// The stroke: the first quarter goes up the stem, the rest round the bowl.
const STEM = 'M28 102V41.5', STEM_LEN = 60.5;
const BOWL = 'M28 44A26 26 0 1 1 28 45.2', BOWL_LEN = 162.2;

const f = (n) => +n.toFixed(3);
const BOX = 'x="-10" y="-10" width="130" height="130"';
export function frameSvg(ms) {
  const p = pen(ms);
  const up = Math.min(1, p / 0.25), round = Math.max(0, (p - 0.25) / 0.75);
  const line = (d, len, part, width) => part <= 0 ? '' :
    `<path d="${d}" fill="none" stroke="#fff" stroke-width="${width}"${part < 1 ? ` stroke-dasharray="${f(len * part)} 999"` : ''}/>`;
  const letters = [...'lutos'].map((c, i) => {
    const v = letter(i)(ms);
    if (v <= 0) return '';
    return `<text x="${f(xs[i] - 0.1 * FONT * (1 - v))}" y="${BASE}" opacity="${f(v)}">${c}</text>`;
  }).join('');
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}">
<defs>
<clipPath id="b"><path d="M-10 -10H130V130H38V47H-10Z"/></clipPath>
<mask id="k" maskUnits="userSpaceOnUse" ${BOX}><rect ${BOX} fill="#fff"/><path transform="translate(55 46.5) scale(${f(1.5 * heart(ms))})" d="${HT}" fill="#000"/></mask>
<mask id="w" maskUnits="userSpaceOnUse" ${BOX}>${line(STEM, STEM_LEN, up, 24)}<g clip-path="url(#b)">${line(BOWL, BOWL_LEN, round, 50)}</g></mask>
</defs>
<g transform="translate(${f(TX)} ${f(TY)}) scale(${K})" fill="${LIGHT}">
<g mask="url(#k)"><g mask="url(#w)"><path d="${SHAPE}"/></g></g>
<g font-family="Unbounded" font-weight="500" font-size="${FONT}">${letters}</g>
</g>
</svg>
`;
}

const name = (i) => `frame-${String(i).padStart(2, '0')}`;

function main() {
  const args = process.argv.slice(2);
  const svgOnly = args[0] === '--svg';
  const out = resolve(svgOnly ? args[1] : args[0] ?? '');
  if (!out || out === resolve('')) { console.error('usage: render-frames.mjs [--svg] <outdir>'); process.exit(2); }
  mkdirSync(out, { recursive: true });
  const work = mkdtempSync(join(tmpdir(), 'pikko-frames-'));
  try {
    const here = dirname(fileURLToPath(import.meta.url));
    const fonts = resolve(here, '../../desktop/fonts/unbounded');
    const conf = join(work, 'fonts.conf');
    writeFileSync(conf, `<?xml version="1.0"?><fontconfig><dir>${fonts}</dir><cachedir>${work}/cache</cachedir></fontconfig>`);
    for (let i = 0; i < FRAMES; i++) {
      const svg = frameSvg((i * 1000) / FPS);
      if (svgOnly) { writeFileSync(join(out, `${name(i)}.svg`), svg); continue; }
      const src = join(work, `${name(i)}.svg`);
      writeFileSync(src, svg);
      execFileSync('rsvg-convert', ['-o', join(out, `${name(i)}.png`), src], {
        // PANGOCAIRO_BACKEND=fc makes a Mac look fonts up through fontconfig too.
        env: { ...process.env, FONTCONFIG_FILE: conf, PANGOCAIRO_BACKEND: 'fc' },
      });
    }
  } finally { rmSync(work, { recursive: true, force: true }); }
  console.log(`rendered ${FRAMES} frames to ${out}`);
}
if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) main();
