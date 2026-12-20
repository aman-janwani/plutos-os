// Frames within PAP's limits: every frame at most maxBytes as JSON and
// maxNodes nodes. A snapshot goes in parts with long values as text deltas
// inside the part sequence (as pap-schema's split_snapshot does,
// core/pap-schema/src/parts.rs); a big diff goes as consecutive diff frames;
// an edit is cut into text_delta frames. fitTree first cuts any node too big
// for a frame alone, in the tree itself, so the provider's copy of the tree
// is exactly what the host holds.
import { marksOf } from "./outside";
import type { FullNode, Tree } from "./nodes";
import { cpLength, jsonStringBytes, splitText, utf8Bytes } from "./text";
import {
  LONG_VALUE_BYTES,
  type ActionDescriptorJson,
  type PapDiffFrame,
  type PapPageFrame,
  type PapPageNode,
  type PapSnapshotFrame,
} from "./types";

/** A frame before it gets its seq. */
export type Unsent<F> = F extends unknown ? Omit<F, "seq"> : never;
export type OutFrame = Unsent<PapPageFrame>;

/** The widest seq or id a frame can carry (2^53 - 1). */
const WIDEST = Number.MAX_SAFE_INTEGER;
const WIDEST_U32 = 0xffff_ffff;

/** UTF-8 bytes of the frame as sent, with the widest seq. */
export function frameBytes(f: OutFrame): number {
  return utf8Bytes(JSON.stringify({ seq: WIDEST, ...f }));
}

const nodeBytes = (n: PapPageNode) => utf8Bytes(JSON.stringify(n));

/** Values longer than this (as JSON) go as text deltas in frames of
 * `maxBytes`. */
export function longLimit(maxBytes: number): number {
  return Math.min(LONG_VALUE_BYTES, Math.floor(maxBytes / 2));
}

/** A node as a snapshot (or a new node in a diff) sends it: every field not
 * at its default. */
export function wire(n: FullNode): PapPageNode {
  const w: PapPageNode = { id: n.id };
  if (n.key) w.key = n.key;
  w.role = n.role;
  if (n.roleRaw) w.roleRaw = n.roleRaw;
  if (n.name) w.name = n.name;
  if (n.description) w.description = n.description;
  if (n.value) w.value = n.value;
  if (n.states) w.states = n.states;
  if (n.bounds.x || n.bounds.y || n.bounds.w || n.bounds.h) w.bounds = n.bounds;
  if (n.children.length) w.children = n.children;
  if (n.actions.length) w.actions = n.actions;
  if (n.relations.length) w.relations = n.relations;
  if (n.text) w.text = n.text;
  if (n.rowCount) w.rowCount = n.rowCount;
  return w;
}

/** The most bytes one node may take, so it fits a snapshot part or a diff
 * frame alone. */
function nodeBudget(maxBytes: number): number {
  const snapshot = frameBytes({ kind: "snapshot", root: WIDEST, nodes: [], focus: WIDEST, more: false, actions: [], documents: [] });
  const diff = frameBytes({ kind: "diff", upserts: [], removed: [WIDEST], focus: WIDEST, more: false });
  return maxBytes - Math.max(snapshot, diff) - 1;
}

/** A cheap upper bound of wire(n)'s size, so most nodes are never
 * stringified to be measured. */
function roughBytes(n: FullNode, limit: number): number {
  const strings = n.key.length + n.roleRaw.length + n.name.length + n.description.length;
  const ids = n.children.length + n.actions.length + n.relations.reduce((k, r) => k + r.targets.length + 2, 0);
  const value = n.value?.text !== undefined ? Math.min(limit, n.value.text.length * 6 + 2) : 32;
  return 400 + strings * 6 + ids * 17 + value;
}

/** wire(n)'s size, with a long value sent as "" (it follows as deltas). */
function sentBytes(n: FullNode, limit: number): number {
  const w = wire(n);
  if (w.value?.text !== undefined && jsonStringBytes(w.value.text) > limit) w.value = { text: "" };
  return nodeBytes(w);
}

/**
 * Cuts, in the tree, every node too big for a frame alone (a list of tens
 * of thousands of children sent without viewport-only): its relations,
 * then its description, then the end of its children, whose subtrees leave
 * the tree; rowCount keeps the original child count. Anything still too big
 * keeps only what places it. The tree is then exactly what will be sent.
 */
export function fitTree(t: Tree, maxBytes: number): void {
  const budget = nodeBudget(maxBytes);
  const limit = longLimit(maxBytes);
  const dropped: number[] = [];
  for (const n of t.order) {
    if (roughBytes(n, limit) <= budget) continue;
    let size = sentBytes(n, limit);
    if (size <= budget) continue;
    n.relations = [];
    size = sentBytes(n, limit);
    if (size <= budget) continue;
    // An outside page's node keeps Plutos's marks: its address, shape and
    // risk floor are what it is judged by.
    n.description = t.outside ? marksOf(n.description) : "";
    size = sentBytes(n, limit);
    if (size > budget && n.children.length) {
      // Room for rowCount too.
      const over = size - budget + 24;
      let keep = n.children.length;
      let saved = 0;
      while (keep > 0 && saved < over) saved += String(n.children[--keep]).length + 1;
      for (const id of n.children.slice(keep)) dropped.push(id);
      n.rowCount ||= n.children.length;
      n.children = n.children.slice(0, keep);
      size = sentBytes(n, limit);
    }
    if (size > budget) {
      n.key = "";
      n.roleRaw = "";
      n.name = "";
      n.actions = [];
    }
  }
  if (!dropped.length) return;
  const gone = new Set<number>();
  const stack = dropped;
  while (stack.length) {
    const id = stack.pop()!;
    const n = t.byId.get(id);
    if (!n || gone.has(id)) continue;
    gone.add(id);
    for (const c of n.children) stack.push(c);
  }
  t.order = t.order.filter((n) => !gone.has(n.id));
  for (const id of gone) {
    t.byId.delete(id);
    t.parent.delete(id);
    t.els.delete(id);
  }
  if (gone.has(t.focus)) t.focus = 0;
}

/** text_delta frames that delete `deleteLen` code points at `start` and
 * insert `insert` there, each at most `maxBytes` as JSON. */
export function deltaFrames(node: number, start: number, deleteLen: number, insert: string, maxBytes: number): OutFrame[] {
  const room = frameBytes({ kind: "text_delta", node, start: WIDEST_U32, deleteLen: WIDEST_U32, insert: "" }) - 2;
  const pieces = insert === "" ? [""] : splitText(insert, maxBytes - room);
  const out: OutFrame[] = [];
  let at = start;
  pieces.forEach((p, i) => {
    out.push({ kind: "text_delta", node, start: at, deleteLen: i === 0 ? deleteLen : 0, insert: p });
    at += cpLength(p);
  });
  return out;
}

export interface SnapshotInput {
  root: number;
  /** Parents before children, each fitting a frame alone (fitTree). */
  nodes: PapPageNode[];
  focus: number;
  actions?: ActionDescriptorJson[];
  documents?: string[];
}

/**
 * Splits a snapshot into frames: snapshot parts (every one with `root`, all
 * but the last with `more: true`), each at most `maxBytes` as JSON and
 * `maxNodes` nodes. A text value over longLimit is sent "" on its node and
 * follows as text_delta inserts after the node parts; the last frame is then
 * an empty snapshot part with `more: false`.
 */
export function splitSnapshot(s: SnapshotInput, maxBytes: number, maxNodes: number): OutFrame[] {
  const limit = longLimit(maxBytes);
  const long: [number, string][] = [];
  const nodes = s.nodes.map((n) => {
    const text = n.value?.text;
    if (text === undefined || jsonStringBytes(text) <= limit) return n;
    long.push([n.id, text]);
    return { ...n, value: { text: "" } };
  });

  // Every part is costed as the widest it can be.
  const skeleton = frameBytes({
    kind: "snapshot",
    root: s.root,
    nodes: [],
    focus: s.focus || WIDEST,
    more: false,
    actions: [],
    documents: [],
  });
  const budget = maxBytes - skeleton - 1;
  const out: OutFrame[] = [];
  const part = (): Unsent<PapSnapshotFrame> => ({ kind: "snapshot", root: s.root, nodes: [], more: true });
  let cur = part();
  let size = skeleton;
  let items = 0;
  const room = (bytes: number, isNode: boolean) => {
    const full = size + bytes + 1 > maxBytes || (isNode && cur.nodes.length >= maxNodes);
    if (full && items > 0) {
      out.push(cur);
      cur = part();
      size = skeleton;
      items = 0;
    }
    size += bytes + 1;
    items++;
  };
  for (const n of nodes) {
    room(nodeBytes(n), true);
    cur.nodes.push(n);
  }
  for (const a of s.actions ?? []) {
    const b = utf8Bytes(JSON.stringify(a));
    if (b > budget) {
      console.warn(`pap: verb ${a.id} is too large for a frame; not sent`);
      continue;
    }
    room(b, false);
    (cur.actions ??= []).push(a);
  }
  for (const d of s.documents ?? []) {
    const b = jsonStringBytes(d);
    if (b > budget) continue;
    room(b, false);
    (cur.documents ??= []).push(d);
  }
  if (long.length) {
    out.push(cur);
    for (const [id, text] of long) out.push(...deltaFrames(id, 0, 0, text, maxBytes));
    cur = part();
  }
  cur.more = false;
  if (s.focus) cur.focus = s.focus;
  out.push(cur);
  return out;
}

/**
 * One diff as consecutive diff frames, each at most `maxBytes` as JSON and
 * `maxNodes` upserts, in the order given (the caller puts the upserts in an
 * order that is valid after every frame). The removed ids follow the
 * upserts, then new action descriptors; focus rides on the last frame.
 * Every frame but the last has `more: true`: the host applies them as one
 * change. Each frame's base seq chains to the one before, as for any frame.
 */
export function splitDiff(
  upserts: PapPageNode[],
  removed: number[],
  focus: number | undefined,
  maxBytes: number,
  maxNodes: number,
  actions: ActionDescriptorJson[] = [],
): OutFrame[] {
  const skeleton = frameBytes({ kind: "diff", upserts: [], removed: [], focus: WIDEST, more: false, actions: [] });
  const out: Unsent<PapDiffFrame>[] = [];
  const frame = (): Unsent<PapDiffFrame> => ({ kind: "diff", upserts: [], removed: [], more: true });
  let cur = frame();
  let size = skeleton;
  const room = (bytes: number, isNode: boolean) => {
    const used = cur.upserts.length + cur.removed.length + (cur.actions?.length ?? 0);
    if (used > 0 && (size + bytes + 1 > maxBytes || (isNode && cur.upserts.length >= maxNodes))) {
      out.push(cur);
      cur = frame();
      size = skeleton;
    }
    size += bytes + 1;
  };
  for (const u of upserts) {
    room(nodeBytes(u), true);
    cur.upserts.push(u);
  }
  for (const id of removed) {
    room(String(id).length, false);
    cur.removed.push(id);
  }
  for (const a of actions) {
    const b = utf8Bytes(JSON.stringify(a));
    if (b > maxBytes - skeleton - 1) {
      console.warn(`pap: verb ${a.id} is too large for a frame; not sent`);
      continue;
    }
    room(b, false);
    (cur.actions ??= []).push(a);
  }
  if (focus !== undefined) cur.focus = focus;
  cur.more = false;
  out.push(cur);
  return out;
}
