// The PAP provider's fixture pages (test page, test-hooks builds only):
// ?probe=pap&fixture=<name> builds one of the pages below in a section of its
// own, starts the provider on that section with every frame pushed to
// window.__papFrames, and observes at once unless &observe=0. Used by
// tests/pap-provider.spec.ts, which registers app verbs through
// window.__papVerbs.
import { startProvider, type Provider } from "../../../lib/pap";
import type { PapPageFrame } from "../../../lib/pap/types";
import { registerUndoVerb, registerVerb } from "../../../lib/pap/verbs";

declare global {
  interface Window {
    __papFrames?: PapPageFrame[];
    __papProvider?: Provider;
    /** The text a fixture's long field holds, for the test to compare. */
    __papExpected?: string;
    /** The next frame of this kind makes the host's send throw, once. */
    __papFailKind?: string;
    __papVerbs?: { registerVerb: typeof registerVerb; registerUndoVerb: typeof registerUndoVerb };
    /** What the actions fixture's controls saw, in order. */
    __papLog?: string[];
    /** The app bridge's `appCall`, on the app carrier: a call to the host. */
    __papAppCall?: (c: unknown) => Promise<unknown>;
  }
}

const TAMIL = "வணக்கம்";
const EMOJI = "😀";

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  attrs: Record<string, string> = {},
  text?: string,
): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  if (text !== undefined) e.textContent = text;
  return e;
}

/** UTF-8 bytes of `s`. */
function bytes(s: string): number {
  return new TextEncoder().encode(s).length;
}

const fixtures: Record<string, (host: HTMLElement) => void> = {
  basic(host) {
    host.append(el("h1", {}, "Practice"));
    host.append(el("button", { "data-pap-key": "save" }, "Save"));
    const pw = el("input", { type: "password", "aria-label": "Password", "data-pap-key": "password" });
    pw.value = "hunter2-secret";
    host.append(pw);
    host.append(el("textarea", { "aria-label": "Notes", "data-pap-key": "notes" }));
    host.append(el("a", { href: "#help" }, "Help"));
  },
  // A see-only area (data-pap-see-only) with a nested control, beside a
  // control outside it and a loose button a test moves into the area.
  seeonly(host) {
    host.append(el("button", { "data-pap-key": "outside" }, "Outside"));
    const area = el("div", { "data-pap-see-only": "", "data-pap-key": "area", role: "group", "aria-label": "Read only" });
    const inner = el("div", {});
    inner.append(el("button", { "data-pap-key": "inside" }, "Inside"));
    area.append(inner);
    host.append(area);
    host.append(el("button", { "data-pap-key": "mover" }, "Mover"));
  },
  // A 10 kB textarea, in Tamil, emoji and English.
  typing(host) {
    const lines: string[] = [];
    let n = 0;
    while (bytes(lines.join("\n")) < 10_000) lines.push(`${TAMIL} ${EMOJI} practice line ${++n}`);
    const t = el("textarea", { "aria-label": "Essay", "data-pap-key": "essay" });
    t.value = lines.join("\n");
    Object.assign(t.style, { width: "600px", height: "300px" });
    host.append(t);
    window.__papExpected = t.value;
  },
  // A 300 kB editable document, one paragraph per line (as ProseMirror
  // draws one).
  longdoc(host) {
    const doc = el("div", {
      contenteditable: "true",
      role: "textbox",
      "aria-multiline": "true",
      "aria-label": "Essay",
      "data-pap-key": "doc",
    });
    doc.classList.add("ProseMirror");
    const lines: string[] = [];
    let size = 0;
    for (let i = 1; size < 300_000; i++) {
      const line = `${TAMIL} ${EMOJI} paragraph ${i}: lorem ipsum dolor sit amet, consectetur adipiscing elit.`;
      lines.push(line);
      size += bytes(line) + 1;
      doc.append(el("p", {}, line));
    }
    host.append(doc);
    window.__papExpected = lines.join("\n");
  },
  many(host) {
    const box = el("div", {});
    for (let i = 1; i <= 5000; i++) box.append(el("button", {}, `Item ${i}`));
    host.append(box);
  },
  // 12,000 buttons in one plain wrapper: more children than one frame holds.
  wide(host) {
    const box = el("div", {});
    for (let i = 1; i <= 12_000; i++) box.append(el("button", {}, `W${i}`));
    host.append(box);
  },
  // Secret text in every place a name or value could read it from.
  secure(host) {
    const p = el("p", {}, "Your code is ");
    p.append(el("span", { "data-pap-secure": "" }, "777123"), " today");
    host.append(p);
    const draft = el("div", { contenteditable: "true", "aria-label": "Draft", "data-pap-key": "draft" }, "hello ");
    draft.append(el("span", { "data-pap-secure": "" }, "pin-9911"), " world");
    host.append(draft);
    host.append(
      el("div", { "data-pap-secure": "", "data-pap-key": "otp", "aria-label": "One-time code", contenteditable: "true" }, "482913"),
    );
    host.append(el("span", { id: "sec-label", "data-pap-secure": "" }, "s3cr3t-label"));
    host.append(el("button", { "aria-labelledby": "sec-label", "data-pap-key": "labelled" }, "Go"));
    const wrap = el("div", { "data-pap-secure": "" });
    wrap.append(el("p", {}, "wrapped-555"));
    host.append(wrap);
    // Labels and captions in secure places, naming things outside them.
    const area = el("div", { "data-pap-secure": "" });
    area.append(el("label", { for: "outside-in" }, "label-leak-42"));
    host.append(area);
    host.append(el("input", { id: "outside-in", "data-pap-key": "outside" }));
    const set = el("fieldset", { "data-pap-key": "set" });
    set.append(el("legend", { "data-pap-secure": "" }, "legend-leak-43"));
    host.append(set);
    const fig = el("figure", { "data-pap-key": "fig" });
    fig.append(el("img", { alt: "chart" }), el("figcaption", { "data-pap-secure": "" }, "caption-leak-44"));
    host.append(fig);
  },
  // Controls for the standard verbs, each logging what it sees.
  actions(host) {
    const log: string[] = [];
    window.__papLog = log;
    let clicks = 0;
    const count = el("button", { "data-pap-key": "count" }, "Clicked 0");
    count.addEventListener("click", () => {
      clicks++;
      count.textContent = `Clicked ${clicks}`;
      log.push("count clicked");
    });
    const off = el("div", { role: "button", tabindex: "0", "aria-disabled": "true", "data-pap-key": "off" }, "Off");
    off.addEventListener("click", () => log.push("off clicked"));
    const name = el("input", { "aria-label": "Name", "data-pap-key": "name" });
    const pw = el("input", { type: "password", "aria-label": "Password", "data-pap-key": "pw" });
    pw.value = "hunter2-secret";
    for (const [key, field] of [
      ["name", name],
      ["pw", pw],
    ] as const) {
      for (const e of ["input", "change"]) field.addEventListener(e, () => log.push(`${key} ${e}`));
    }
    const more = el("button", { "aria-expanded": "false", "data-pap-key": "more" }, "More");
    more.addEventListener("click", () => {
      log.push("more clicked");
      more.setAttribute("aria-expanded", more.getAttribute("aria-expanded") === "true" ? "false" : "true");
    });
    const lines = el("ul", { "aria-label": "Lines", "data-pap-key": "lines" });
    // An ARIA slider the app draws: no value the page can set.
    const dial = el("div", { role: "slider", tabindex: "0", "aria-label": "Volume", "aria-valuenow": "5", "data-pap-key": "dial" });
    host.append(count, off, name, pw, more, lines, dial);
  },
  // Pixels the page draws itself (Task 34): a canvas, a video and a slide
  // marked data-pap-canvas (its own elements aren't read), beside a toolbar.
  canvas(host) {
    const bar = el("div", { role: "toolbar", "aria-label": "Format" });
    bar.append(el("button", { "data-pap-key": "bold" }, "Bold"));
    const drawing = el("canvas", { "aria-label": "Drawing", "data-pap-key": "drawing", width: "200", height: "100" });
    const clip = el("video", { "aria-label": "Clip", "data-pap-key": "clip" });
    Object.assign(clip.style, { display: "block", width: "200px", height: "100px" });
    const slide = el("div", { "data-pap-canvas": "", "data-pap-key": "slide", role: "group", "aria-label": "Slide 1" });
    Object.assign(slide.style, { width: "300px", height: "200px" });
    const pin = el("input", { type: "password", "aria-label": "PIN", "data-pap-key": "pin" });
    pin.value = "4321";
    slide.append(el("p", {}, "Quarterly plan"), el("button", {}, "Inner"), pin);
    host.append(bar, drawing, clip, slide);
  },
  // A 5,000-row grid that shows about 16 rows at a time.
  grid(host) {
    const grid = el("div", { role: "grid", "aria-label": "Marks", "data-pap-key": "marks" });
    Object.assign(grid.style, { height: "400px", width: "600px", overflow: "auto" });
    for (let i = 1; i <= 5000; i++) {
      const row = el("div", { role: "row" });
      Object.assign(row.style, { display: "flex", height: "24px" });
      row.append(el("div", { role: "gridcell" }, `Row ${i}`));
      row.append(el("div", { role: "gridcell" }, `A${i}`));
      row.append(el("div", { role: "gridcell" }, `B${i}`));
      grid.append(row);
    }
    host.append(grid);
  },
};

/** Builds fixture `name` and starts the provider on it. */
/** `carrier` "app": the provider runs on the app bridge (startAppProvider),
 * its frames going out as `pap_frame` calls the mock bridge records, and the
 * host's events coming in as events; observing is the host's to say. */
export function mountPapFixture(name: string, observe: boolean, maxPartBytes?: number, carrier?: string): void {
  const host = el("section", { "aria-label": "PAP fixture" });
  Object.assign(host.style, {
    position: "fixed",
    inset: "0",
    overflow: "auto",
    zIndex: "1",
    padding: "16px",
    background: "#fff",
    color: "#000",
  });
  (fixtures[name] ?? fixtures.basic!)(host);
  document.body.append(host);
  const frames: PapPageFrame[] = [];
  window.__papFrames = frames;
  const send = (f: PapPageFrame) => {
    if (window.__papFailKind === f.kind) {
      window.__papFailKind = undefined;
      throw new Error("the host refused the frame");
    }
    frames.push(f);
  };
  window.__papVerbs = { registerVerb, registerUndoVerb };
  if (carrier === "app") {
    // Loaded only here: the app bridge takes over the page's host events.
    void import("../../../lib/appbridge").then((b) => {
      window.__papAppCall = (c) => b.appCall(c as Parameters<typeof b.appCall>[0]);
      window.__papProvider = b.startAppProvider({ root: host, maxPartBytes });
    });
    return;
  }
  window.__papProvider = startProvider({ root: host, send, maxPartBytes });
  if (observe) window.__papProvider.observed(true);
}
