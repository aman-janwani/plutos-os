// Run: node --test tools/pap-web-page.test.mjs
// The page for web developers (docs/design/pap/web.md) and the code that reads
// a page (desktop/ui/src/lib/pap) must name the same attributes.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const codeDir = join(root, "desktop/ui/src/lib/pap");
const pagePath = join(root, "docs/design/pap/web.md");
const ATTR = /data-(?:pap|pikko)-[a-z]+(?:-[a-z]+)*/g;

function names(text) {
  return new Set(text.match(ATTR) ?? []);
}

function codeAttributes() {
  const all = new Set();
  for (const f of readdirSync(codeDir).filter((n) => n.endsWith(".ts"))) {
    for (const a of names(readFileSync(join(codeDir, f), "utf8"))) all.add(a);
  }
  return all;
}

const page = () => readFileSync(pagePath, "utf8");

test("every_attribute_in_the_page_is_in_the_code", () => {
  const inCode = codeAttributes();
  const inPage = names(page());
  assert.ok(inPage.size > 0, "the page names no attribute");
  for (const a of inPage) assert.ok(inCode.has(a), `${a} is on the page but nothing in the code reads it`);
});

test("every_attribute_in_the_code_is_in_the_page", () => {
  const inPage = names(page());
  for (const a of codeAttributes()) assert.ok(inPage.has(a), `${a} is read by the code but the page doesn't list it`);
});

test("the page links the limits, the spec and the licence", () => {
  const p = page();
  assert.match(p, /\]\(web-limits\.md\)/);
  assert.match(p, /\]\(\.\.\/2026-12-17-pap-for-web-apps\.md\)/);
  assert.match(p, /Apache-2\.0/);
  assert.match(p, /pap-conformance --web <url> --report/);
  assert.match(p, /Task 44g/);
});
