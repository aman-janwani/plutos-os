// Node's own modules, typed here only as far as this test uses them (the app's
// type check has no Node types).
const { readFileSync, readdirSync } = require("fs") as {
  readFileSync(path: string, encoding: "utf8"): string;
  readdirSync(path: string): string[];
};
const { join } = require("path") as { join(...parts: string[]): string };
declare const __dirname: string;

// Maestro applies a flow's `env:` after the runner's `-e NAME=value`, so a
// default in the flow silently replaces the value the runner passed (the
// paired flow once typed an empty link this way).
const dir = join(__dirname, "../../e2e");

function passedWithE(): Set<string> {
  const names = new Set<string>();
  for (const f of readdirSync(dir).filter((n) => n.endsWith(".sh"))) {
    for (const m of readFileSync(join(dir, f), "utf8").matchAll(/-e\s+"?([A-Z_][A-Z0-9_]*)=/g)) names.add(m[1]);
  }
  return names;
}

function envDefaults(flow: string): string[] {
  const header = flow.split(/^---$/m)[0];
  const env = header.match(/^env:\n((?:[ \t]+.*\n?)*)/m);
  if (!env) return [];
  return [...env[1].matchAll(/^[ \t]+([A-Z_][A-Z0-9_]*):/gm)].map((m) => m[1]);
}

test("the runners pass the pairing link with -e", () => {
  expect(passedWithE()).toContain("LINK");
});

test.each(readdirSync(dir).filter((n) => n.endsWith(".yaml")))("%s gives no default to a value the runner passes", (name) => {
  const passed = passedWithE();
  const clash = envDefaults(readFileSync(join(dir, name), "utf8")).filter((v) => passed.has(v));
  expect(clash).toEqual([]);
});

test("a flow default for a passed value is caught", () => {
  expect(envDefaults('appId: x\nenv:\n  LINK: ""\n---\n- launchApp\n')).toEqual(["LINK"]);
});
