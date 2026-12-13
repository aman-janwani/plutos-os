// Bundles the phone app into dist/: index.html, index.js, index.css, the two
// font files, the icons, the manifest and the service worker (given the list of
// files to keep and a version made from their contents).
// All addresses are relative, so dist/ can be served from any folder: the
// root of a host, or a sub-path such as /plutos-phone/. The relay's address is
// not in the build at all: it comes from the QR.
//   PLUTOS_PHONE_TEST=1 also builds dist/test.html, the screens on fake state
//   (the Playwright goldens). A release build never has it.
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdirSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import * as esbuild from "esbuild";

const withTest = process.env.PLUTOS_PHONE_TEST === "1";
rmSync("dist", { recursive: true, force: true });
mkdirSync("dist/fonts", { recursive: true });

const fonts = [
  ["node_modules/@fontsource-variable/unbounded/files/unbounded-latin-wght-normal.woff2", "dist/fonts/unbounded-latin.woff2"],
  ["node_modules/@fontsource-variable/inter/files/inter-latin-wght-normal.woff2", "dist/fonts/inter-latin.woff2"],
];
for (const [from, to] of fonts) cpSync(from, to);

const common = {
  bundle: true,
  format: "iife",
  target: ["es2023", "safari16", "chrome110"],
  jsx: "automatic",
  jsxImportSource: "preact",
  loader: { ".woff2": "file" },
  external: ["./fonts/*"],
  legalComments: "none",
  minify: !withTest,
  sourcemap: false,
  logLevel: "warning",
};

await esbuild.build({ ...common, entryPoints: { index: "src/main.tsx" }, outdir: "dist" });
if (withTest) {
  await esbuild.build({ ...common, entryPoints: { test: "tests/screens/test-page.tsx" }, outdir: "dist" });
  writeFileSync("dist/test.html", readFileSync("src/index.html", "utf8").replace('href="index.css"', 'href="test.css"').replace('src="index.js"', 'src="test.js"').replace(/<link rel="manifest"[^>]*>\n\s*/, ""));
}

cpSync("src/index.html", "dist/index.html");
cpSync("src/manifest.webmanifest", "dist/manifest.webmanifest");
cpSync("src/icons", "dist/icons", { recursive: true });

function walk(dir, base = dir) {
  return readdirSync(dir).flatMap((n) => {
    const p = join(dir, n);
    return statSync(p).isDirectory() ? walk(p, base) : [p.slice(base.length + 1)];
  });
}
const files = walk("dist").filter((f) => f !== "sw.js" && !f.startsWith("test") ).sort();
const hash = createHash("sha256");
for (const f of files) hash.update(f).update(readFileSync(join("dist", f)));
const version = hash.digest("hex").slice(0, 12);
const list = ["./", ...files.map((f) => `./${f}`)];
writeFileSync("dist/sw.js", readFileSync("src/sw.js", "utf8").replace("__VERSION__", version).replace("__FILES__", JSON.stringify(list)));
console.log(`phone: built dist/ (${files.length} files, version ${version})`);
if (!existsSync("dist/index.js")) process.exit(1);
