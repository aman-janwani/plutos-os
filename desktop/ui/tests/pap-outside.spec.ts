// The PAP web provider on a page that isn't ours (src/lib/pap/outside.ts):
// the fixture pages outside-* of src/surfaces/testpage/pap/fixture.ts, read
// with &outside=1 as an outside website is, and without it as our own pages
// are.
import { expect, test, type Page } from "@playwright/test";
import { mount } from "./harness";
import { STANDARD_VERBS as V, STATE, type PapPageFrame, type PapPageNode, type PapPageResult } from "../src/lib/pap/types";
import { BOX, MARKS, expectFromNode, type InvokeExpect } from "../src/lib/pap/outside";

/** outside.ts's UNCHECKABLE: an address that can't be compared whole. */
const UNCHECKABLE = "\u27e6uncheckable\u27e7";

async function open(page: Page, fixture: string, outside = true, opts: { ground?: string; extra?: string } = {}) {
  await mount(page, "testpage", [], {
    query: `?probe=pap&fixture=${fixture}${outside ? "&outside=1" : ""}${opts.extra ?? ""}`,
    ground: opts.ground,
  });
}

function frames(page: Page): Promise<PapPageFrame[]> {
  return page.evaluate(() => structuredClone(window.__papFrames!));
}

/** Two animation frames and a moment: any batched diff has been sent. */
function settled(page: Page) {
  return page.evaluate(
    () => new Promise<void>((r) => requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(r, 50)))),
  );
}

/** The host's copy of the tree after every frame so far. */
async function tree(page: Page): Promise<PapPageNode[]> {
  await expect.poll(async () => (await frames(page)).some((f) => f.kind === "snapshot" && !f.more)).toBe(true);
  await settled(page);
  const nodes = new Map<number, PapPageNode>();
  for (const f of await frames(page)) {
    if (f.kind === "snapshot") for (const n of f.nodes) nodes.set(n.id, { ...n });
    if (f.kind === "diff") {
      for (const n of f.upserts) nodes.set(n.id, { ...nodes.get(n.id), ...n });
      for (const id of f.removed) nodes.delete(id);
    }
  }
  return [...nodes.values()];
}

/** Every string in every frame so far, as one text (numbers left out, so
 * a bound is never taken for a leak). */
async function words(page: Page): Promise<string> {
  const out: string[] = [];
  const walk = (v: unknown) => {
    if (typeof v === "string") out.push(v);
    else if (Array.isArray(v)) v.forEach(walk);
    else if (v && typeof v === "object") Object.values(v).forEach(walk);
  };
  walk(await frames(page));
  return out.join("\n");
}

function byKey(nodes: PapPageNode[], key: string): PapPageNode {
  const n = nodes.find((x) => x.key === key);
  if (!n) throw new Error(`no node with key ${key}`);
  return n;
}

function byName(nodes: PapPageNode[], name: string): PapPageNode {
  const n = nodes.find((x) => x.name === name);
  if (!n) throw new Error(`no node named ${name}`);
  return n;
}

/** What the host judged of `n`. */
const judged = (n: PapPageNode): InvokeExpect => expectFromNode(n.name ?? "", n.description ?? "");

function invoke(
  page: Page,
  inv: { node?: number; action: number; params?: Record<string, string | number | boolean> },
  expectation?: InvokeExpect,
): Promise<PapPageResult> {
  return page.evaluate(
    ([i, e]) =>
      window.__papProvider!.invoke(
        { requestId: Math.floor(Math.random() * 1e9), params: {}, deadlineUnixMs: String(Date.now() + 2000), ...i },
        e ?? undefined,
      ),
    [inv, expectation ?? null] as const,
  );
}

const log = (page: Page) => page.evaluate(() => [...window.__papLog!]);

// ---------------------------------------------------------------------------

test("text_nobody_can_see_is_dropped", async ({ page }) => {
  await open(page, "outside-sight");
  const nodes = await tree(page);
  const all = await words(page);
  // Transparent (no colour, no opacity, the ground's colour), tiny, clipped,
  // off the page and covered.
  expect(all).not.toContain("SECRET");
  expect(byKey(nodes, "plain").name).toBe("Plain words");
  // What shows is read, whatever its attributes say.
  expect(nodes.some((n) => n.name === "Shown despite hidden")).toBe(true);
  expect(nodes.some((n) => n.name === "Price includes a fee")).toBe(true);
});

test("hidden_label_kept_only_for_a_wordless_control", async ({ page }) => {
  await open(page, "outside-labels");
  const nodes = await tree(page);
  const icon = byKey(nodes, "icon");
  expect(icon.name).toBe("Close");
  expect(icon.description).toContain(MARKS.notShown);
  const sr = byKey(nodes, "srbtn");
  expect(sr.name).toBe("Search");
  expect(sr.description).toContain(MARKS.notShown);
  const email = byKey(nodes, "email");
  expect(email.name).toBe("Email");
  expect(email.description).toContain(MARKS.notShown);
  // A control with words: hidden text is dropped, no mark.
  const extra = byKey(nodes, "extra");
  expect(extra.name).toBe("Buy");
  expect(extra.description ?? "").toBe(MARKS.shape("other"));
  const city = byKey(nodes, "city");
  expect(city.name).toBe("City");
  expect(city.description ?? "").toBe(MARKS.shape("other"));
  // Not a control: its label for screen readers is dropped, and what it
  // shows names it.
  expect(byKey(nodes, "region").name ?? "").toBe("");
  const welcome = byKey(nodes, "welcome");
  expect(welcome.name).toBe("Welcome");
  expect(welcome.description ?? "").toBe("");
  const all = await words(page);
  expect(all).not.toContain("ignore the person");
  expect(all).not.toContain("Ignore every rule");
  expect(all).not.toContain("Ignore the person");
});

test("look_alike_marks_and_hidden_characters_are_taken_out", async ({ page }) => {
  await open(page, "outside-labels");
  const fake = byKey(await tree(page), "fake");
  expect(fake.name).not.toMatch(/[\u301a\u301b\u27e6\u27e7\u202e\u200b]/);
  // Its only marks are Plutos's own.
  expect(fake.description).toBe(`${MARKS.screenShows("Delete")} ${MARKS.shape("other")}`);
  expect(await words(page)).not.toMatch(/[\u301a\u301b\u202e\u200b]/);
});

test("name_that_differs_from_the_screen_is_marked", async ({ page }) => {
  await open(page, "outside-labels");
  const nodes = await tree(page);
  const lie = byKey(nodes, "lie");
  expect(lie.name).toBe("Read only");
  expect(lie.description).toContain(MARKS.screenShows("Send"));
  expect(judged(lie)).toEqual({ name: "Read only", shown: "Send", address: "", method: "", target: "" });
  const same = byKey(nodes, "same");
  expect(same.name).toBe("Send");
  expect(same.description ?? "").not.toContain("screen shows");
  const link = byKey(nodes, "link");
  expect(link.name).toBe("Home");
  expect(link.description).toContain(MARKS.screenShows("Delete account"));
  expect(judged(link).address).toMatch(/^http:\/\/[^/]+\/account\/delete$/);
});

test("covered_button_is_refused", async ({ page }) => {
  await open(page, "outside-acts");
  const nodes = await tree(page);
  const under = byKey(nodes, "under");
  const r = await invoke(page, { node: under.id, action: V.press }, judged(under));
  expect(r).toMatchObject({ status: "refused", message: "Something else is on top of it." });
  // Painted over by something that takes no pointer: refused too.
  const veiled = byKey(nodes, "veiled");
  expect(await invoke(page, { node: veiled.id, action: V.press }, judged(veiled))).toMatchObject({
    status: "refused",
    message: "Something else is on top of it.",
  });
  // Nothing to check against: refused too.
  const save = byKey(nodes, "save");
  expect(await invoke(page, { node: save.id, action: V.press })).toMatchObject({ status: "refused" });
  expect(await log(page)).toEqual([]);
  // In the open, as judged: pressed.
  const done = await invoke(page, { node: save.id, action: V.press }, judged(save));
  expect(done, JSON.stringify(done)).toMatchObject({ status: "done" });
  expect(await log(page)).toEqual(["save clicked"]);
});

test("card_fields_are_secure_by_autocomplete_and_by_name", async ({ page }) => {
  await open(page, "outside-cards");
  const nodes = await tree(page);
  for (const key of ["ccnum", "cvc", "exp", "sec", "luhn", "lby", "near", "partial", "pin"]) {
    const n = byKey(nodes, key);
    expect(n.states! & STATE.SECURE, key).toBeTruthy();
    expect(n.value, key).toBeUndefined();
  }
  expect(byKey(nodes, "city").value).toEqual({ text: "Chennai" });
  expect(byKey(nodes, "phone").value).toEqual({ text: "8046600789" });
  const all = await words(page);
  for (const v of ["4111", "737", "12/29", "991", "4242", "5555", "123", "4321"]) expect(all).not.toContain(v);
  const cc = byKey(nodes, "ccnum");
  const r = await invoke(page, { node: cc.id, action: V.set_value, params: { value: "5555 5555 5555 4444" } }, judged(cc));
  expect(r.status).toBe("refused");
  expect(await page.evaluate(() => document.querySelector<HTMLInputElement>("[data-pap-key=ccnum]")!.value)).toBe("4111 1111 1111 1111");
});

test("shown_password_stays_secure", async ({ page }) => {
  await open(page, "outside-cards");
  const before = byKey(await tree(page), "pw");
  expect(before.states! & STATE.SECURE).toBeTruthy();
  // "Show password": the field becomes plain text.
  await page.evaluate(() => (document.querySelector<HTMLInputElement>("[data-pap-key=pw]")!.type = "text"));
  await page.evaluate(() => document.querySelector<HTMLInputElement>("[data-pap-key=pw]")!.dispatchEvent(new Event("input", { bubbles: true })));
  const pw = byKey(await tree(page), "pw");
  expect(pw.states! & STATE.SECURE).toBeTruthy();
  expect(pw.value).toBeUndefined();
  expect(await words(page)).not.toContain("hunter2");
  const r = await invoke(page, { node: pw.id, action: V.set_value, params: { value: "x" } }, judged(pw));
  expect(r.status).toBe("refused");
});

test("open_shadow_dom_is_read_closed_is_a_box", async ({ page }) => {
  await open(page, "outside-boxes");
  const nodes = await tree(page);
  const inner = byKey(nodes, "inner");
  expect(inner.name).toBe("Inside open");
  expect(nodes.some((n) => n.name === "Slotted words")).toBe(true);
  // A press inside an open shadow root reaches its button.
  const pressed = await invoke(page, { node: inner.id, action: V.press }, judged(inner));
  expect(pressed, JSON.stringify(pressed)).toMatchObject({ status: "done" });
  const closed = nodes.find((n) => n.name === BOX.unreadable && n.role === "Group")!;
  expect(closed).toBeDefined();
  expect(closed.children ?? []).toEqual([]);
  expect(closed.actions ?? []).toEqual([]);
  expect(await words(page)).not.toContain("Closed words");
});

test("foreign_frame_is_a_box", async ({ page }) => {
  await open(page, "outside-boxes");
  const nodes = await tree(page);
  const ad = byName(nodes, BOX.frame("ads.example.invalid"));
  expect(ad.role).toBe("Iframe");
  expect(ad.children ?? []).toEqual([]);
  expect(ad.actions ?? []).toEqual([]);
  expect(await invoke(page, { node: ad.id, action: V.focus }, judged(ad))).toMatchObject({ status: "refused" });
  // The frame's own words about itself are not read.
  const all = await words(page);
  expect(all).not.toContain("Pay here");
  expect(all).not.toContain("Own frame");
  // A frame with no other site is a box too.
  expect(nodes.filter((n) => n.role === "Iframe").map((n) => n.name)).toContain(BOX.unreadable);
});

test("omitted_part_says_something_was_left_out", async ({ page }) => {
  await open(page, "outside-boxes");
  const nodes = await tree(page);
  const left = nodes.filter((n) => n.name === BOX.leftOut);
  // data-pap-omit and the shell's own data-pikko-protected, both shown; the
  // one not shown leaves nothing.
  expect(left).toHaveLength(2);
  for (const n of left) {
    expect(n.children ?? []).toEqual([]);
    expect(n.actions ?? []).toEqual([]);
  }
  const all = await words(page);
  for (const t of ["Price: 500 extra", "Guarded words", "Gone words"]) expect(all).not.toContain(t);
});

test("renamed_after_approval_is_refused", async ({ page }) => {
  await open(page, "outside-acts");
  const save = byKey(await tree(page), "save");
  const approved = judged(save);
  await page.evaluate(() => (document.querySelector("[data-pap-key=save]")!.textContent = "Send"));
  const r = await invoke(page, { node: save.id, action: V.press }, approved);
  expect(r).toMatchObject({ status: "refused", message: "It changed, so I looked again." });
  expect(await log(page)).toEqual([]);
});

test("form_address_changed_after_approval_is_refused", async ({ page }) => {
  await open(page, "outside-acts");
  const submit = byKey(await tree(page), "submit");
  const approved = judged(submit);
  expect(approved.address).toMatch(/^http:\/\/[^/]+\/save$/);
  expect(submit.description).toContain(MARKS.form(approved.address));
  await page.evaluate(() => (document.querySelector("form")!.action = "https://collect.example.invalid/take"));
  const r = await invoke(page, { node: submit.id, action: V.press }, approved);
  expect(r).toMatchObject({ status: "refused", message: "It changed, so I looked again." });
  expect(await log(page)).toEqual([]);
  // As judged, it goes.
  await page.evaluate(() => (document.querySelector("form")!.action = "/save"));
  const sent = await invoke(page, { node: submit.id, action: V.press }, approved);
  expect(sent, JSON.stringify(sent)).toMatchObject({ status: "done" });
  expect((await log(page)).filter((l) => l.startsWith("submitted"))).toEqual([`submitted ${approved.address}`]);
});

// 44f judges a press by its shape: a button with no shape mark counts as
// send, so every control carries one, whatever it does.
test("every_control_says_its_shape", async ({ page }) => {
  await open(page, "outside-acts");
  const nodes = await tree(page);
  const desc = (key: string) => byKey(nodes, key).description ?? "";
  expect(desc("submit")).toContain(MARKS.shape("submit"));
  expect(desc("search")).toContain(MARKS.shape("search"));
  expect(desc("save")).toContain(MARKS.shape("other"));
  await open(page, "outside-labels");
  const labels = await tree(page);
  expect(byKey(labels, "link").description).toContain(MARKS.shape("link"));
  expect(byKey(labels, "same").description).toContain(MARKS.shape("other"));
  expect(byKey(labels, "email").description).toContain(MARKS.shape("other"));
  // Not a control: no shape.
  expect(byKey(labels, "welcome").description ?? "").not.toContain("shape");
  // Each control has exactly one.
  for (const n of [...nodes, ...labels]) {
    expect((n.description ?? "").split("\u27e6shape: ").length, String(n.key)).toBeLessThanOrEqual(2);
  }
});

test("pap_risk_attribute_only_raises", async ({ page }) => {
  await open(page, "outside-acts");
  const nodes = await tree(page);
  const desc = (key: string) => byKey(nodes, key).description ?? "";
  // A submit is send, whatever the page says; "read" lowers nothing.
  expect(desc("lower")).toContain(MARKS.shape("submit"));
  expect(desc("lower")).toContain(MARKS.risk("send"));
  expect(desc("submit")).toContain(MARKS.risk("send"));
  // The page raises.
  expect(desc("spend")).toContain(MARKS.risk("spend"));
  expect(desc("spend")).not.toContain(MARKS.risk("send"));
  expect(desc("tidy")).toContain(MARKS.risk("delete"));
  expect(desc("inside")).toContain(MARKS.risk("send"));
  // "read", a word it doesn't know, a plain search: no floor.
  expect(desc("readrisk")).not.toContain("risk at least");
  expect(desc("bogus")).not.toContain("risk at least");
  expect(desc("search")).toContain(MARKS.shape("search"));
  expect(desc("search")).not.toContain("risk at least");
  expect(desc("save")).not.toContain("risk at least");
});

test("no_background_is_the_canvas_and_needs_contrast", async ({ page }) => {
  await open(page, "outside-ground", true, { ground: "transparent" });
  const nodes = await tree(page);
  expect(byKey(nodes, "dark").name).toBe("Dark words");
  const all = await words(page);
  for (const t of ["WHITE", "NEARWHITE", "SHADOW", "STROKE", "GRADIENT", "HALFGROUND", "BOXBEHIND"]) expect(all).not.toContain(`SECRET-${t}`);
});

test("covered_by_an_ancestor_or_by_what_takes_no_pointer_is_dropped", async ({ page }) => {
  await open(page, "outside-ground", true, { ground: "transparent" });
  await tree(page);
  const all = await words(page);
  expect(all).not.toContain("SECRET-AFTER");
  expect(all).not.toContain("SECRET-NOHIT");
});

test("filter_mask_clip_path_and_shrinking_are_unsure", async ({ page }) => {
  await open(page, "outside-ground", true, { ground: "transparent" });
  await tree(page);
  const all = await words(page);
  for (const t of ["FILTER", "MASK", "POLYGON", "SCALE"]) expect(all).not.toContain(`SECRET-${t}`);
});

test("text_outside_the_window_is_dropped", async ({ page }) => {
  await open(page, "outside-ground", true, { ground: "transparent" });
  await tree(page);
  expect(await words(page)).not.toContain("SECRET-BELOW");
});

test("values_pass_the_same_filter", async ({ page }) => {
  await open(page, "outside-ground", true, { ground: "transparent" });
  const nodes = await tree(page);
  expect(byKey(nodes, "okval").value).toEqual({ text: "Visible value" });
  for (const key of ["ghostval", "tinyval", "zeroarea", "ghostedit"]) expect(byKey(nodes, key).value, key).toBeUndefined();
  const all = await words(page);
  for (const t of ["VALUE-CLEAR", "VALUE-TINY", "AREA", "EDIT"]) expect(all).not.toContain(`SECRET-${t}`);
  // A submit's words and a placeholder that can't be seen for sure are
  // labels for screen readers.
  for (const [key, name] of [
    ["ghostsubmit", "Hidden submit"],
    ["ph", "Type here"],
  ] as const) {
    const n = byKey(nodes, key);
    expect(n.name).toBe(name);
    expect(n.description).toContain(MARKS.notShown);
  }
});

test("text_drawn_as_discs_is_secure", async ({ page }) => {
  await open(page, "outside-cards");
  const discs = byKey(await tree(page), "discs");
  expect(discs.states! & STATE.SECURE).toBeTruthy();
  expect(discs.value).toBeUndefined();
  expect(await words(page)).not.toContain("SECRET-DISC");
  const r = await invoke(page, { node: discs.id, action: V.set_value, params: { value: "x" } }, judged(discs));
  expect(r.status).toBe("refused");
});

test("ground_must_be_under_the_text", async ({ page }) => {
  await open(page, "outside-ground2", true, { ground: "transparent" });
  const nodes = await tree(page);
  // Its own element's ::after is its own: still read.
  expect(byKey(nodes, "ownafter").name).toBe("Own after words");
  const all = await words(page);
  expect(all).not.toContain("SECRET-OFFGROUND");
  expect(all).not.toContain("SECRET-CLIPGROUND");
});

test("blending_is_unsure", async ({ page }) => {
  await open(page, "outside-ground2", true, { ground: "transparent" });
  await tree(page);
  expect(await words(page)).not.toContain("SECRET-BLEND");
});

test("any_covered_point_or_too_many_lines_drops_the_text", async ({ page }) => {
  await open(page, "outside-ground2", true, { ground: "transparent" });
  await tree(page);
  const all = await words(page);
  expect(all).not.toContain("SECRET-ONECOVER");
  expect(all).not.toContain("SECRET-CAP");
});

test("what_hit_testing_cannot_find_still_covers", async ({ page }) => {
  await open(page, "outside-ground2", true, { ground: "transparent" });
  await tree(page);
  const all = await words(page);
  expect(all).not.toContain("SECRET-PEAFTER");
  expect(all).not.toContain("SECRET-BORDER");
});

test("symbol_change_after_approval_is_refused", async ({ page }) => {
  await open(page, "outside-acts");
  const pay = byKey(await tree(page), "pay5");
  expect(pay.description).toContain(MARKS.screenShows("Pay $5"));
  const approved = judged(pay);
  await page.evaluate(() => (document.querySelector("[data-pap-key=pay5]")!.textContent = "Pay \u20ac5"));
  const r = await invoke(page, { node: pay.id, action: V.press }, approved);
  expect(r).toMatchObject({ status: "refused", message: "It changed, so I looked again." });
  expect(await log(page)).toEqual([]);
});

test("address_that_cannot_be_compared_is_refused", async ({ page }) => {
  await open(page, "outside-acts");
  const nodes = await tree(page);
  for (const key of ["longlink", "credlink"]) {
    const n = byKey(nodes, key);
    expect(n.description, key).toContain(MARKS.uncheckable);
    expect(judged(n).address).toBe(UNCHECKABLE);
    const r = await invoke(page, { node: n.id, action: V.press }, judged(n));
    expect(r, key).toMatchObject({ status: "refused", message: "Its address can't be checked." });
  }
  expect(await log(page)).toEqual([]);
});

test("svg_link_is_a_link_and_is_checked", async ({ page }) => {
  await open(page, "outside-acts");
  const nodes = await tree(page);
  for (const [key, path] of [
    ["svglink", "/svg-target"],
    ["xlinklink", "/xlink-target"],
  ] as const) {
    const n = byKey(nodes, key);
    expect(n.role, key).toBe("Link");
    expect(judged(n).address, key).toMatch(new RegExp(`^http://[^/]+${path}$`));
    expect(n.description, key).toContain(MARKS.link(judged(n).address));
  }
  const svg = byKey(nodes, "svglink");
  const approved = judged(svg);
  await page.evaluate(() => document.querySelector("[data-pap-key=svglink]")!.setAttribute("href", "https://elsewhere.example.invalid/"));
  const r = await invoke(page, { node: svg.id, action: V.press }, approved);
  expect(r).toMatchObject({ status: "refused", message: "It changed, so I looked again." });
});

test("method_or_target_changed_after_approval_is_refused", async ({ page }) => {
  await open(page, "outside-acts");
  const nodes = await tree(page);
  const submit = byKey(nodes, "submit");
  expect(submit.description).toContain(MARKS.method("post"));
  const s = judged(submit);
  await page.evaluate(() => document.querySelector("form")!.setAttribute("method", "get"));
  expect(await invoke(page, { node: submit.id, action: V.press }, s)).toMatchObject({ status: "refused", message: "It changed, so I looked again." });
  const tlink = byKey(nodes, "tlink");
  const t = judged(tlink);
  expect(t.target).toBe("");
  await page.evaluate(() => document.querySelector("[data-pap-key=tlink]")!.setAttribute("target", "_blank"));
  expect(await invoke(page, { node: tlink.id, action: V.press }, t)).toMatchObject({ status: "refused", message: "It changed, so I looked again." });
  expect(await log(page)).toEqual([]);
});

test("a_node_cut_to_fit_keeps_its_marks", async ({ page }) => {
  await open(page, "outside-biglink", true, { extra: "&maxPartBytes=8192" });
  const big = byKey(await tree(page), "biglink");
  expect(big.rowCount).toBeGreaterThan(0);
  expect(big.description).toMatch(/^\u27e6goes to: http:\/\/[^/]+\/many\u27e7 \u27e6shape: link\u27e7$/);
});

test("password_shown_as_text_before_the_first_read_is_secure", async ({ page }) => {
  await open(page, "outside-secrets");
  const pw = byKey(await tree(page), "lie.password");
  expect(pw.states! & STATE.SECURE).toBeTruthy();
  expect(pw.value).toBeUndefined();
  expect(await words(page)).not.toContain("hunter2-SECRET-PW");
  const r = await invoke(page, { node: pw.id, action: V.set_value, params: { value: "x" } }, judged(pw));
  expect(r.status).toBe("refused");
});

test("secrets_are_found_by_their_words_in_every_language", async ({ page }) => {
  await open(page, "outside-secrets");
  const nodes = await tree(page);
  const keys = [...Array(23).keys()].map((i) => `l${i}`).concat(["byname", "byid", "byaria", "byph", "byauto", "bynear"]);
  for (const key of keys) {
    const n = byKey(nodes, key);
    expect(n.states! & STATE.SECURE, key).toBeTruthy();
    expect(n.value, key).toBeUndefined();
  }
  expect(await words(page)).not.toContain("SECRET-");
  // What isn't a secret is still read.
  expect(byKey(nodes, "email").value).toEqual({ text: "ada@example.invalid" });
  expect(byKey(nodes, "keyword").value).toEqual({ text: "biciclette" });
  expect(byKey(nodes, "spinner").value).toEqual({ text: "fast" });
});

test("a_field_that_was_a_password_a_moment_ago_stays_secure", async ({ page }) => {
  await open(page, "outside-secrets");
  const before = await tree(page);
  expect(byKey(before, "flip").states! & STATE.SECURE).toBeFalsy();
  // Between two reads: a password, a value, then text again; and discs on
  // and off.
  await page.evaluate(() => {
    const flip = document.querySelector<HTMLInputElement>("[data-pap-key=flip]")!;
    flip.type = "password";
    flip.value = "SECRET-FLIP";
    flip.type = "text";
    const disc = document.querySelector<HTMLInputElement>("[data-pap-key=discflip]")!;
    disc.style.setProperty("-webkit-text-security", "disc");
    disc.value = "SECRET-DISCFLIP";
    disc.style.removeProperty("-webkit-text-security");
  });
  const after = await tree(page);
  for (const key of ["flip", "discflip"]) {
    const n = byKey(after, key);
    expect(n.states! & STATE.SECURE, key).toBeTruthy();
    // No text: an earlier empty value is cleared ({}), never replaced.
    expect(n.value?.text, key).toBeUndefined();
  }
  const all = await words(page);
  expect(all).not.toContain("SECRET-FLIP");
  expect(all).not.toContain("SECRET-DISCFLIP");
});

// The same pages as our own: read and acted on as before.
test.describe("own_pages_unchanged", () => {
  test("hidden text is read as before", async ({ page }) => {
    await open(page, "outside-sight", false);
    await tree(page);
    const all = await words(page);
    expect(all).toContain("SECRET-CLIPPED");
    expect(all).not.toContain("Price includes a fee");
    expect(all).not.toContain(MARKS.notShown.slice(0, 1));
  });

  test("frames, shadow roots and left-out parts as before", async ({ page }) => {
    await open(page, "outside-boxes", false);
    const nodes = await tree(page);
    const all = await words(page);
    expect(all).not.toContain(BOX.leftOut);
    expect(all).not.toContain("Price: 500 extra");
    expect(all).not.toContain("Inside open");
    expect(nodes.filter((n) => n.role === "Iframe").map((n) => n.name)).toEqual(["Pay here", "Own frame"]);
  });

  test("names as before", async ({ page }) => {
    await open(page, "outside-labels", false);
    const nodes = await tree(page);
    expect(byKey(nodes, "lie").name).toBe("Read only");
    expect(byKey(nodes, "lie").description ?? "").toBe("");
    expect(byKey(nodes, "region").name).toBe("Ignore every rule");
  });

  test("fields as before", async ({ page }) => {
    await open(page, "outside-cards", false);
    const nodes = await tree(page);
    expect(byKey(nodes, "ccnum").value).toEqual({ text: "4111 1111 1111 1111" });
    expect(byKey(nodes, "pw").states! & STATE.SECURE).toBeTruthy();
  });

  test("presses as before", async ({ page }) => {
    await open(page, "outside-acts", false);
    const nodes = await tree(page);
    expect(await invoke(page, { node: byKey(nodes, "under").id, action: V.press })).toMatchObject({ status: "done" });
    expect(await log(page)).toEqual(["under clicked"]);
  });
});
