// DOM and ARIA -> PAP nodes. One walk of the provider's root builds the whole
// tree as the page shows it now; observe.ts compares two walks field by
// field. What becomes a node:
//
// - the root, every element with a role (ARIA or its tag's), a data-pap-key,
//   a label or focus, and a plain element with text of its own (a "Label")
//   unless a node around it already takes its name from its content;
// - not: hidden, aria-hidden, display:none, and decorative images and SVGs.
//   Plain wrappers pass their children up to the nearest node.
//
// Controls (buttons, fields, images…) are leaves, and so are canvases: a
// <canvas>, a <video>, and any element marked data-pap-canvas (a slide, a
// game board) is one Canvas node whose pixels are its content, so nothing
// inside it is read (Task 34), apart from its secure parts: each is still a
// node (no value), so its bounds can be blacked out. A list, grid or table with
// more than `viewportRows` rows sends only the rows that show, plus the total
// in rowCount. A secure element (a password field, or anything marked
// data-pap-secure) never carries its value or caret, its text is never read
// (not for its own name, an ancestor's name, a label reference or an
// editable's value), and it stays secure for its element's lifetime. Inside
// an element marked data-pap-see-only, nodes offer no verb but scrolling.
// An element the shell protects (data-pikko-protected: an agent card, an
// approval, a banner) or leaves out (data-pap-omit: the home's thread, a
// never-show app's dock item) is never read at all: no node, no text, not
// as a label. Inside data-pap-no-title, title attributes (hover text) are
// never read; a data-pap-no-value field's value and caret are never read.
//
// The root also offers the page's app verbs (verbs.ts): the node a verb is
// chosen from. A see-only root offers none.
//
// Bounds are layout points (CSS px), relative to the surface's top-left
// corner, whatever the screen's scale: the host's own rects are points too.
// A page in a frame (an Office tab) adds where its frame is in the window.
// While its frame isn't shown (another tab is), nothing in it is anywhere on
// screen: every node is offscreen, has no bounds and no focus, whatever the
// page's own layout says. Its root and verbs stay, so it can still be asked to
// do things by name.
import {
  LEAF,
  NAME_FROM_CONTENT,
  PRESSABLE,
  SELECTABLE,
  TEXT_ENTRY,
  VIEWPORT_ROWS,
  isEditableRoot,
  roleOf,
  type RoleInfo,
} from "./roles";
import { cpToUtf16, editableText, isBlock, utf16ToCp } from "./text";
import { verbDescriptors } from "./verbs";
import {
  STANDARD_VERBS as V,
  STATE,
  type PapRect,
  type PapRelationJson,
  type PapRole,
  type PapTextInfoJson,
  type PapValueJson,
  type RelationKind,
} from "./types";

/** A node with every field present, defaults included. */
export interface FullNode {
  id: number;
  key: string;
  role: PapRole;
  roleRaw: string;
  name: string;
  description: string;
  value?: PapValueJson;
  states: number;
  bounds: PapRect;
  children: number[];
  actions: number[];
  relations: PapRelationJson[];
  text?: PapTextInfoJson;
  rowCount: number;
}

/** One walk's tree. */
export interface Tree {
  root: number;
  /** Every node, parents before children, children in reading order. */
  order: FullNode[];
  byId: Map<number, FullNode>;
  parent: Map<number, number>;
  els: Map<number, Element>;
  /** The focused node's id, 0 when none. */
  focus: number;
}

export interface Limits {
  /** Lists, grids and tables with more rows are sent viewport-only. */
  viewportRows: number;
  /** The walk stops adding nodes past this many (a huge DOM). */
  maxNodes: number;
  /** ... and visiting elements past this many (plain wrappers included). */
  maxVisits: number;
  /** ... and descending past this depth. */
  maxDepth: number;
}

/** Names, descriptions and keys are cut to this many code points (at most
 * 4 KB as UTF-8, the string table's limit). */
const TEXT_MAX = 1000;
/** Text deeper than this under a node is not read (no unbounded recursion). */
const TEXT_DEPTH = 256;
/** Targets kept per relation. */
const TARGETS_MAX = 64;
const SKIP_TAGS = new Set(["SCRIPT", "STYLE", "TEMPLATE", "NOSCRIPT", "HEAD", "META", "LINK", "TITLE", "BR", "WBR"]);
const RELATIONS: [attr: string, kind: RelationKind][] = [
  ["aria-labelledby", "labelled_by"],
  ["aria-controls", "controls"],
  ["aria-errormessage", "error_message"],
];
const VALUE_NOW_ROLES = new Set<PapRole>(["Slider", "SpinButton", "ScrollBar", "ProgressIndicator", "Meter", "Splitter"]);
const SECURE_AUTOCOMPLETE = /\b(current-password|new-password|one-time-code)\b/i;

interface Box {
  left: number;
  top: number;
  right: number;
  bottom: number;
}

interface Ctx {
  /** Inside a viewport-only container: its rows, and where they show. */
  rows?: Set<Element>;
  rowClip?: Box;
  /** A node around takes its name from its content. */
  named: boolean;
  inert: boolean;
}

/** Elements found secure once stay secure: a password field shown as text
 * ("show password") still never sends its value. */
const secureEls = new WeakSet<Element>();

export function isSecure(el: Element): boolean {
  if (secureEls.has(el)) return true;
  if (
    el.hasAttribute("data-pap-secure") ||
    (el instanceof HTMLInputElement && (el.type === "password" || SECURE_AUTOCOMPLETE.test(el.autocomplete)))
  ) {
    secureEls.add(el);
    return true;
  }
  return false;
}

/** Keeps ids for elements across walks: from 1, never reused. */
export class TreeBuilder {
  private ids = new WeakMap<Element, number>();
  private next = 1;

  idOf(el: Element): number {
    let id = this.ids.get(el);
    if (id === undefined) {
      id = this.next++;
      this.ids.set(el, id);
    }
    return id;
  }

  /** The id of an element in the last walk, if it has one. */
  peek(el: Element): number | undefined {
    return this.ids.get(el);
  }

  /** An element left the tree: if it comes back, it gets a new id. */
  retire(el: Element) {
    this.ids.delete(el);
  }

  /** The consumer lost the tree (not observed): every element gets a new id
   * when next seen. */
  forgetAll() {
    this.ids = new WeakMap();
  }

  build(root: Element, limits: Limits): Tree {
    return new Walk(this, root, limits).run();
  }
}

class Walk {
  private tree: Tree;
  private count = 0;
  private visits = 0;
  private cut = false;
  private cutMarked = false;
  private readonly active: Element | null;
  private readonly sel: Selection | null;
  private readonly pending: [FullNode, RelationKind, Element[]][] = [];
  /** Where the page is in the surface; null while its frame isn't shown. */
  private readonly origin = frameOrigin();

  constructor(
    private b: TreeBuilder,
    private root: Element,
    private limits: Limits,
  ) {
    this.tree = { root: 0, order: [], byId: new Map(), parent: new Map(), els: new Map(), focus: 0 };
    this.active = this.origin ? document.activeElement : null;
    this.sel = document.getSelection();
  }

  run(): Tree {
    const viewport: Box = { left: 0, top: 0, right: window.innerWidth, bottom: window.innerHeight };
    const top: number[] = [];
    this.visit(this.root, viewport, { named: false, inert: false }, 0, top);
    const t = this.tree;
    t.root = top[0] ?? 0;
    for (const [node, kind, els] of this.pending) {
      const targets = els.flatMap((e) => {
        const id = this.b.peek(e);
        return id !== undefined && t.byId.has(id) ? [id] : [];
      });
      if (targets.length) node.relations.push({ kind, targets });
    }
    const focus = this.active ? this.b.peek(this.active) : undefined;
    t.focus = focus !== undefined && t.byId.has(focus) ? focus : 0;
    return t;
  }

  /** Adds the ids of `el`'s nodes (itself, or its children's when it is a
   * plain wrapper) to `out`. */
  private visit(el: Element, clip: Box, ctx: Ctx, depth: number, out: number[]) {
    if (this.count >= this.limits.maxNodes || ++this.visits > this.limits.maxVisits) {
      this.cut = true;
      return;
    }
    const isRoot = el === this.root;
    if (!isRoot) {
      if (SKIP_TAGS.has(el.tagName.toUpperCase())) return;
      if (el.hasAttribute("hidden") || el.getAttribute("aria-hidden") === "true") return;
      if (isUnread(el)) return;
      if (el instanceof HTMLInputElement && el.type === "hidden") return;
      // A row of a viewport-only container counts only where it shows.
      if (ctx.rows?.has(el) && !meets(el.getBoundingClientRect(), ctx.rowClip!)) return;
    }
    const shown = rendered(el);
    if (shown === "none" && !isRoot) return;
    const inert = ctx.inert || el.hasAttribute("inert");
    const info = roleOf(el);
    const ownText = hasOwnText(el);
    const rect = el.getBoundingClientRect();
    const sb = scrollBox(el);
    const inner = sb === "none" ? clip : intersect(clip, paddingBox(el, rect));
    // A secure element is always one node, and nothing in it is walked.
    const secret = !isRoot && isSecure(el);
    const include = isRoot || (shown === "box" && (secret || wanted(el, info, ownText, ctx)));
    if (!include && secret) return;
    if (!include) {
      if (depth < this.limits.maxDepth) this.kids(el, inner, { ...ctx, inert }, depth + 1, out);
      return;
    }

    const node = this.node(el, info, ownText, rect, clip, sb === "scroll", inert, isRoot);
    if (isRoot && !(node.states & STATE.SEE_ONLY)) node.actions.push(...verbDescriptors().map((d) => d.index));
    out.push(node.id);
    if (node.role === "Canvas" && !isSecure(el) && depth < this.limits.maxDepth) {
      // A canvas is its pixels, but a secure part inside it is still a node,
      // so its bounds can be blacked out (Task 34). Nothing else is read.
      this.securesIn(el, inner, { ...ctx, inert, rows: undefined, rowClip: undefined }, depth + 1, node.children);
      for (const c of node.children) this.tree.parent.set(c, node.id);
      return;
    }
    if (LEAF.has(node.role) || isSecure(el) || depth >= this.limits.maxDepth) return;

    const kidCtx: Ctx = { named: ctx.named || NAME_FROM_CONTENT.has(node.role), inert, rows: ctx.rows, rowClip: ctx.rowClip };
    const rowRoles = VIEWPORT_ROWS[node.role];
    if (rowRoles) {
      const rows = rowsOf(el, rowRoles);
      const declared = Number.parseInt(el.getAttribute("aria-rowcount") ?? "", 10);
      const total = Math.max(rows.length, Number.isFinite(declared) ? declared : 0);
      if (total > this.limits.viewportRows) {
        node.rowCount = total;
        kidCtx.rows = new Set(rows);
        kidCtx.rowClip = intersect(inner, paddingBox(el, rect));
      } else {
        kidCtx.rows = undefined;
        kidCtx.rowClip = undefined;
      }
    }
    this.kids(el, inner, kidCtx, depth + 1, node.children);
    for (const c of node.children) this.tree.parent.set(c, node.id);
    if (this.cut && !this.cutMarked) {
      // The innermost node whose children a cap cut. Its rowCount is the
      // element's child count: an estimate of the original child count
      // (the nodes under plain wrappers that were never walked are unknown).
      this.cutMarked = true;
      if (!node.rowCount) node.rowCount = el.childElementCount;
    }
  }

  /** The outermost secure elements inside `canvas`, each as its one node. */
  private securesIn(canvas: Element, clip: Box, ctx: Ctx, depth: number, out: number[]) {
    for (const s of canvas.querySelectorAll("[data-pap-secure], input")) {
      if (!isSecure(s)) continue;
      let p = s.parentElement;
      while (p && p !== canvas && !isSecure(p)) p = p.parentElement;
      if (p === canvas) this.visit(s, clip, ctx, depth, out);
    }
  }

  private kids(el: Element, clip: Box, ctx: Ctx, depth: number, out: number[]) {
    for (let c = el.firstElementChild; c; c = c.nextElementSibling) this.visit(c, clip, ctx, depth, out);
  }

  private node(
    el: Element,
    info: RoleInfo,
    ownText: boolean,
    rect: DOMRect,
    clip: Box,
    scrollable: boolean,
    inert: boolean,
    isRoot: boolean,
  ): FullNode {
    const id = this.b.idOf(el);
    const secure = isSecure(el);
    const role = nodeRole(info, ownText, secure);
    const focused = el === this.active;
    const name = nameOf(el, role, isRoot, secure);
    // A framed page's root shows exactly when its frame does: that is how the
    // host knows which tab is in front.
    const shows = this.origin !== null && ((isRoot && window.frameElement !== null) || meets(rect, clip));
    const node: FullNode = {
      id,
      key: clean(el.getAttribute("data-pap-key") ?? ""),
      role,
      roleRaw: info.raw ?? "",
      name,
      description: descriptionOf(el, name),
      states: statesOf(el, focused, secure, inert, shows),
      bounds: this.origin ? toRect(rect, this.origin) : { x: 0, y: 0, w: 0, h: 0 },
      children: [],
      actions: actionsOf(el, role, secure, scrollable),
      relations: [],
      rowCount: 0,
    };
    if (!secure && !valueUnread(el)) {
      if (isEditableRoot(el)) {
        const et = editableText(el, focused || el.contains(this.active) ? this.sel : null, isSecure);
        node.value = { text: et.text };
        if (et.caret !== undefined) node.text = textInfo(et.caret, et.selectionStart, et.selectionEnd);
      } else {
        node.value = valueOf(el, role);
        if (focused) node.text = fieldText(el);
      }
    }
    for (const [attr, kind] of RELATIONS) {
      const els = idrefs(el, attr);
      if (els.length) this.pending.push([node, kind, els.slice(0, TARGETS_MAX)]);
    }
    this.count++;
    this.tree.order.push(node);
    this.tree.byId.set(id, node);
    this.tree.els.set(id, el);
    return node;
  }
}

function nodeRole(info: RoleInfo, ownText: boolean, secure: boolean): PapRole {
  if (info.role === "GenericContainer" && ownText) return "Label";
  if (secure && TEXT_ENTRY.has(info.role)) return "PasswordInput";
  return info.role;
}

/** What `el`'s node offers now, read from the element as it is (an invoke
 * checks this, not the last walk's copy, which may be a frame old). */
export function liveNode(el: Element): { role: PapRole; actions: number[]; enabled: boolean; secure: boolean } {
  const secure = isSecure(el);
  const role = nodeRole(roleOf(el), hasOwnText(el), secure);
  const inert = el.closest("[inert]") !== null;
  return {
    role,
    actions: actionsOf(el, role, secure, scrollBox(el) === "scroll"),
    enabled: !isDisabled(el, inert),
    secure,
  };
}

// ---------------------------------------------------------------------------
// What is a node
// ---------------------------------------------------------------------------

function wanted(el: Element, info: RoleInfo, ownText: boolean, ctx: Ctx): boolean {
  if (el.hasAttribute("data-pap-key")) return true;
  if (info.presentational) return focusable(el);
  if (info.explicit) return true;
  if (info.role === "SvgRoot") return hasLabel(el) || el.querySelector(":scope > title") !== null;
  if (info.role !== "GenericContainer") return true;
  if (focusable(el) || hasLabel(el)) return true;
  return ownText && !ctx.named;
}

function hasLabel(el: Element): boolean {
  return (
    (el.getAttribute("aria-label") ?? "").trim() !== "" ||
    (el.getAttribute("aria-labelledby") ?? "").trim() !== "" ||
    titleOf(el) !== ""
  );
}

function hasOwnText(el: Element): boolean {
  for (let c = el.firstChild; c; c = c.nextSibling) {
    if (c.nodeType === Node.TEXT_NODE && /\S/.test((c as Text).data)) return true;
  }
  return false;
}

/** "box": shown; "contents": not drawn itself, but its children may be
 * (display: contents, visibility: hidden); "none": nothing in it shows. */
function rendered(el: Element): "box" | "contents" | "none" {
  if (typeof el.checkVisibility === "function") {
    if (el.checkVisibility({ visibilityProperty: true })) return "box";
    if (el.checkVisibility()) return "contents";
  } else if (el.getClientRects().length > 0) {
    return "box";
  }
  return getComputedStyle(el).display === "contents" ? "contents" : "none";
}

function focusable(el: Element): boolean {
  if (el.hasAttribute("tabindex") || isEditableRoot(el)) return true;
  switch (el.tagName) {
    case "A":
    case "AREA":
      return el.hasAttribute("href");
    case "INPUT":
      return (el as HTMLInputElement).type !== "hidden";
    case "BUTTON":
    case "SELECT":
    case "TEXTAREA":
    case "SUMMARY":
    case "IFRAME":
      return true;
  }
  return false;
}

/** The rows of a viewport-only container: its own, not a nested one's. */
function rowsOf(container: Element, rowRoles: ReadonlySet<PapRole>): Element[] {
  const out: Element[] = [];
  const candidates = container.querySelectorAll("[role], tr, li, option");
  for (const r of candidates) {
    if (!rowRoles.has(roleOf(r).role)) continue;
    let p = r.parentElement;
    while (p && p !== container && !VIEWPORT_ROWS[roleOf(p).role]) p = p.parentElement;
    if (p === container) out.push(r);
  }
  return out;
}

// ---------------------------------------------------------------------------
// Fields
// ---------------------------------------------------------------------------

/** Whitespace and control characters as single spaces, trimmed, cut to
 * TEXT_MAX code points. */
function clean(s: string): string {
  const t = s.replace(/[\s\u0000-\u001f\u007f]+/g, " ").trim();
  return t.length > TEXT_MAX ? t.slice(0, cpToUtf16(t, TEXT_MAX)) : t;
}

/** The visible text in `el`, words of separate blocks apart, stopping once
 * there is more than a name needs (a huge subtree costs no more). */
function textIn(el: Element): string {
  const parts: string[] = [];
  let size = 0;
  const walk = (n: Node, depth = 0): boolean => {
    if (depth > TEXT_DEPTH) return true;
    if (n.nodeType === Node.TEXT_NODE) {
      const d = (n as Text).data;
      parts.push(d);
      size += d.length;
      return size < TEXT_MAX * 2;
    }
    if (n.nodeType !== Node.ELEMENT_NODE) return true;
    const e = n as Element;
    if (
      SKIP_TAGS.has(e.tagName.toUpperCase()) ||
      e.hasAttribute("hidden") ||
      e.getAttribute("aria-hidden") === "true" ||
      isSecure(e) ||
      isUnread(e)
    ) {
      return true;
    }
    if (e.tagName === "IMG") {
      parts.push(` ${e.getAttribute("alt") ?? ""} `);
      return true;
    }
    if (e instanceof HTMLInputElement || e instanceof HTMLTextAreaElement || e instanceof HTMLSelectElement) return true;
    const block = e !== el && (isBlock(e) || e.hasAttribute("role"));
    if (block) parts.push(" ");
    for (let c = e.firstChild; c; c = c.nextSibling) if (!walk(c, depth + 1)) return false;
    if (block) parts.push(" ");
    return true;
  };
  walk(el);
  return clean(parts.join(""));
}

function idrefs(el: Element, attr: string): Element[] {
  const v = el.getAttribute(attr);
  if (!v) return [];
  const doc = el.ownerDocument;
  return v
    .trim()
    .split(/\s+/)
    .slice(0, TARGETS_MAX)
    .flatMap((id) => {
      const t = doc.getElementById(id);
      return t ? [t] : [];
    });
}

/** What marks an element the shell protects from computer control (an
 * agent card, an approval, a banner). The same name as protect.ts's
 * PROTECTED_ATTR, not imported: that module pulls in the shell's bridge,
 * which an app page must never load. */
const PROTECTED_ATTR = "data-pikko-protected";

/** Leaves an element and everything in it out of the tree. */
const OMIT_ATTR = "data-pap-omit";
const UNREAD = `[${PROTECTED_ATTR}], [${OMIT_ATTR}]`;

/** `el` is protected by the shell or left out: it and everything in it are
 * never read. */
function isUnread(el: Element): boolean {
  return el.hasAttribute(PROTECTED_ATTR) || el.hasAttribute(OMIT_ATTR);
}

/** `el` or an element around it is never read. */
function insideUnread(el: Element): boolean {
  return el.closest(UNREAD) !== null;
}

/** `el`'s hover text, unless it is inside data-pap-no-title. */
function titleOf(el: Element): string {
  if (el.closest("[data-pap-no-title]")) return "";
  return clean(el.getAttribute("title") ?? "");
}

/** `el`'s value is never read (an ask field's draft). */
function valueUnread(el: Element): boolean {
  return el.hasAttribute("data-pap-no-value");
}

/** `el` or an element around it is secure. */
export function insideSecure(el: Element): boolean {
  for (let e: Element | null = el; e; e = e.parentElement) if (isSecure(e)) return true;
  return false;
}

function refText(el: Element, attr: string): string {
  return clean(
    idrefs(el, attr)
      .filter((t) => !insideSecure(t) && !insideUnread(t))
      .map((t) => clean(t.getAttribute("aria-label") ?? "") || textIn(t))
      .join(" "),
  );
}

function nameOf(el: Element, role: PapRole, isRoot: boolean, secure: boolean): string {
  const by = refText(el, "aria-labelledby");
  if (by) return by;
  const label = clean(el.getAttribute("aria-label") ?? "");
  if (label) return label;
  if (isRoot) {
    const title = clean(document.title);
    if (title) return title;
  }
  if (el instanceof HTMLInputElement && ["button", "submit", "reset"].includes(el.type)) {
    const v = clean(el.value);
    if (v) return v;
  }
  if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement || el instanceof HTMLSelectElement) {
    const labels = [...(el.labels ?? [])]
      .filter((l) => !insideSecure(l) && !insideUnread(l))
      .map(textIn)
      .filter(Boolean)
      .join(" ");
    if (labels) return clean(labels);
    const ph = clean(el.getAttribute("placeholder") ?? "");
    if (ph) return ph;
  }
  if (el.tagName === "IMG" || el.tagName === "AREA" || (el instanceof HTMLInputElement && el.type === "image")) {
    const alt = clean(el.getAttribute("alt") ?? "");
    if (alt) return alt;
  }
  const caption = { FIELDSET: "legend", FIGURE: "figcaption", TABLE: "caption" }[el.tagName];
  if (caption) {
    const c = el.querySelector(`:scope > ${caption}`);
    if (c && !insideSecure(c) && !insideUnread(c)) {
      const t = textIn(c);
      if (t) return t;
    }
  }
  if (el.tagName === "svg") {
    const t = el.querySelector(":scope > title");
    if (t) return clean(t.textContent ?? "");
  }
  if (NAME_FROM_CONTENT.has(role) && !secure) {
    const t = textIn(el);
    if (t) return t;
  }
  return titleOf(el);
}

function descriptionOf(el: Element, name: string): string {
  const by = refText(el, "aria-describedby");
  if (by) return by;
  const d = clean(el.getAttribute("aria-description") ?? "");
  if (d) return d;
  const title = titleOf(el);
  return title !== name ? title : "";
}

function isDisabled(el: Element, inert: boolean): boolean {
  return inert || el.getAttribute("aria-disabled") === "true" || safeMatches(el, ":disabled");
}

function statesOf(el: Element, focused: boolean, secure: boolean, inert: boolean, shows: boolean): number {
  let s = 0;
  if (!isDisabled(el, inert)) s |= STATE.ENABLED;
  if (focused) s |= STATE.FOCUSED;
  if (el.getAttribute("aria-selected") === "true" || (el instanceof HTMLOptionElement && el.selected)) s |= STATE.SELECTED;
  if (
    el.getAttribute("aria-checked") === "true" ||
    el.getAttribute("aria-pressed") === "true" ||
    (el instanceof HTMLInputElement && (el.type === "checkbox" || el.type === "radio") && el.checked)
  ) {
    s |= STATE.CHECKED;
  }
  const details = el instanceof HTMLDetailsElement ? el : el.tagName === "SUMMARY" ? el.parentElement : null;
  if (el.getAttribute("aria-expanded") === "true" || (details instanceof HTMLDetailsElement && details.open)) {
    s |= STATE.EXPANDED;
  }
  if (el.getAttribute("aria-busy") === "true") s |= STATE.BUSY;
  if (!shows) s |= STATE.OFFSCREEN;
  if (secure) s |= STATE.SECURE;
  if (el.getAttribute("aria-required") === "true" || (el as { required?: unknown }).required === true) s |= STATE.REQUIRED;
  const invalid = el.getAttribute("aria-invalid");
  if (invalid !== null && invalid !== "false") s |= STATE.INVALID;
  if (el.closest("[data-pap-see-only]")) s |= STATE.SEE_ONLY;
  return s;
}

function safeMatches(el: Element, sel: string): boolean {
  try {
    return el.matches(sel);
  } catch {
    return false;
  }
}

function valueOf(el: Element, role: PapRole): PapValueJson | undefined {
  const num = (n: number): PapValueJson | undefined => (Number.isFinite(n) ? { number: n } : undefined);
  if (el instanceof HTMLInputElement) {
    if (el.type === "range") return num(el.valueAsNumber);
    if (["checkbox", "radio", "button", "submit", "reset", "image", "file", "hidden"].includes(el.type)) return undefined;
    return { text: el.value };
  }
  if (el instanceof HTMLTextAreaElement) return { text: el.value };
  if (el instanceof HTMLSelectElement) {
    return { text: [...el.selectedOptions].map((o) => clean(o.label || o.text)).join(", ") };
  }
  if (el instanceof HTMLProgressElement || el instanceof HTMLMeterElement) return num(el.value);
  const now = el.getAttribute("aria-valuenow");
  if (now !== null && VALUE_NOW_ROLES.has(role)) return num(Number.parseFloat(now));
  return undefined;
}

function textInfo(caret: number, start?: number, end?: number): PapTextInfoJson {
  return start === undefined || end === undefined || start === end ? { caret } : { caret, selectionStart: start, selectionEnd: end };
}

/** Caret and selection of a focused input or textarea, in code points. */
function fieldText(el: Element): PapTextInfoJson | undefined {
  if (!(el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement)) return undefined;
  try {
    const { selectionStart: s, selectionEnd: e, value } = el;
    if (s === null || e === null) return undefined;
    const start = utf16ToCp(value, s);
    const end = utf16ToCp(value, e);
    return textInfo(el.selectionDirection === "backward" ? start : end, start, end);
  } catch {
    return undefined;
  }
}

function actionsOf(el: Element, role: PapRole, secure: boolean, scrollable: boolean): number[] {
  const a: number[] = [];
  if (PRESSABLE.has(role)) a.push(V.press);
  if (focusable(el)) a.push(V.focus);
  const readOnly =
    el.getAttribute("aria-readonly") === "true" ||
    ((el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) && el.readOnly);
  // Only what the set_value verb can set: a native field or an editable
  // root (an ARIA slider or spin button the app draws has no value to set).
  const native = el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement || el instanceof HTMLSelectElement;
  const settable =
    isEditableRoot(el) ||
    (native && (TEXT_ENTRY.has(role) || ["Slider", "SpinButton", "ComboBox", "ColorWell"].includes(role)));
  if (!secure && !readOnly && settable) a.push(V.set_value);
  if (SELECTABLE.has(role) || (el.hasAttribute("aria-selected") && ["Row", "Cell", "GridCell"].includes(role))) {
    a.push(V.select);
  }
  if (el.hasAttribute("aria-expanded") || el.tagName === "DETAILS" || el.tagName === "SUMMARY") a.push(V.expand, V.collapse);
  // An app marks the elements it draws a context menu for.
  if (el.hasAttribute("data-pap-context-menu")) a.push(V.context_menu);
  if (a.length) a.push(V.scroll_into_view);
  if (scrollable && !LEAF.has(role)) a.push(V.scroll_by);
  // A part the app publishes to be read only (Settings' pages, whose every
  // change goes through agentd's set_pref tiers): it may be scrolled to read
  // it, nothing more, so an invoke of any other verb there is refused.
  if (el.closest("[data-pap-see-only]")) return a.filter((v) => v === V.scroll_into_view || v === V.scroll_by);
  return a;
}

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

const I32 = 2 ** 31 - 1;
const i32 = (n: number) => Math.max(-I32, Math.min(I32, Math.round(n)));

/** Where this page's viewport is in the surface: 0,0 unless the page is in a
 * frame, whose content box it then fills. Null while that frame has no box (a
 * tab that isn't shown): inside it, the page's own rectangles and
 * checkVisibility() still read as if it were. */
function frameOrigin(): { x: number; y: number } | null {
  const frame = window.frameElement;
  if (!frame) return { x: 0, y: 0 };
  if (frame.getClientRects().length === 0) return null;
  const r = frame.getBoundingClientRect();
  return { x: r.left + frame.clientLeft, y: r.top + frame.clientTop };
}

/** Layout points (CSS px), relative to the surface, whose `origin` the
 * viewport is at. */
function toRect(r: DOMRect, origin: { x: number; y: number }): PapRect {
  return { x: i32(r.left + origin.x), y: i32(r.top + origin.y), w: Math.max(0, i32(r.width)), h: Math.max(0, i32(r.height)) };
}

function meets(r: DOMRect | Box, clip: Box): boolean {
  return !(r.right <= clip.left || r.left >= clip.right || r.bottom <= clip.top || r.top >= clip.bottom);
}

function intersect(a: Box, b: Box): Box {
  return {
    left: Math.max(a.left, b.left),
    top: Math.max(a.top, b.top),
    right: Math.min(a.right, b.right),
    bottom: Math.min(a.bottom, b.bottom),
  };
}

function paddingBox(el: Element, r: DOMRect): Box {
  const left = r.left + el.clientLeft;
  const top = r.top + el.clientTop;
  return { left, top, right: left + el.clientWidth, bottom: top + el.clientHeight };
}

/** Whether `el` clips its overflowing content, and whether one can scroll
 * it. Reads the style only when something overflows. */
function scrollBox(el: Element): "none" | "clip" | "scroll" {
  if (el.scrollHeight <= el.clientHeight && el.scrollWidth <= el.clientWidth) return "none";
  const s = getComputedStyle(el);
  const scroll = (v: string) => v === "auto" || v === "scroll";
  if (scroll(s.overflowX) || scroll(s.overflowY)) return "scroll";
  const clips = (v: string) => v === "hidden" || v === "clip";
  return clips(s.overflowX) || clips(s.overflowY) ? "clip" : "none";
}
