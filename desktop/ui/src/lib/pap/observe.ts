// The provider: while observed, it sends one snapshot, then per animation
// frame a diff of what changed (a MutationObserver plus input, focus, scroll
// and selection events mark the tree dirty; so does the page's frame, if it has
// one, being shown, hidden or resized), split into consecutive diff
// frames when it is big; a snapshot is sent only when observation starts or
// the host asks for one. Text values change through text_delta frames, never
// by resending the value. While not observed it listens to nothing and
// builds nothing.
//
// It also runs the invokes the host sends (actions.ts has the rules): one at
// a time, in order, each at most once.
//
// A press of a node by a real input event (a trusted click: a mouse button,
// or Enter or Space on a button) goes as an `activated` frame with `byUser`,
// so a wait for the student's press can end (do-it-yourself mode). A click a
// script makes (an invoke's, or the page's own) isn't trusted and sends
// nothing. `byUser` means "a real input event", not "the person": the
// helper's own injected pointer and keys are real events to the page too.
// A lesson never acts, so there every real event is the person's; a session
// that can act must never take a press after its own input as theirs.
import { Invoker } from "./actions";
import { TreeBuilder, markSecure, type FullNode, type Tree } from "./nodes";
import { Settle } from "./settle";
import { deltaFrames, fitTree, longLimit, splitDiff, splitSnapshot, wire, type OutFrame } from "./parts";
import { jsonStringBytes, textDelta } from "./text";
import {
  MAX_PART_BYTES,
  MAX_PART_NODES,
  type ActionDescriptorJson,
  type PapPageFrame,
  type PapPageInvoke,
  type PapPageNode,
  type PapPageResult,
  type PapValueJson,
} from "./types";
import { onVerbsChanged, verbDescriptors } from "./verbs";
import { flatContains, wasSecret, type InvokeExpect } from "./outside";

export interface ProviderOptions {
  /** Takes each frame, in order (the host's carrier). */
  send(f: PapPageFrame): void;
  /** The surface's root element (default: <body>). */
  root?: Element;
  /** Frame limits, at most PAP's (64 KiB as JSON, 2,000 nodes). */
  maxPartBytes?: number;
  maxPartNodes?: number;
  /** Lists, grids and tables with more rows send only the visible ones. */
  viewportRows?: number;
  /** File tokens of the documents open in the page, sent with every
   * snapshot (the host turns them into paths). Call `snapshot()` when they
   * change. */
  documents?: () => string[];
  /** The page isn't ours (a website, through the browser add-on): it is read
   * and acted on by outside.ts's rules. Our own pages never set it. */
  outside?: boolean;
}

export interface Provider {
  /** Stops for good (the page is going away). */
  stop(): void;
  /** The host says whether anyone observes the surface. On: a snapshot, then
   * diffs. Off: nothing is built. Each element keeps its id for the life of
   * the page, observed or not (spec, Node), so an invoke resolved just
   * before a re-observe still reaches the element it was meant for. */
  observed(on: boolean): void;
  /** Sends a fresh snapshot (a resync), if observed. */
  snapshot(): void;
  /** The page is busy (a save, an export) or done with it: each true
   * needs its false. Calls to the host in flight, a page still loading and
   * an `aria-busy` root count as busy too (settle.ts); idle is sent after
   * the last of them ends. */
  settle(busy: boolean): void;
  /** Runs an action the host sends: a standard verb on a node, or an app
   * verb (verbs.ts). A late invoke never runs (`refused`, "late"); the reply
   * names the frame that shows the result. On an outside page, `expect` is
   * what the host judged (outside.ts); a verb that acts needs it. */
  invoke(inv: PapPageInvoke, expect?: InvokeExpect): Promise<PapPageResult>;
}

/** A list, grid or table past this many rows is sent viewport-only. */
export const VIEWPORT_ROWS = 200;
/** The tree stops growing here, whatever the DOM holds. */
const MAX_TREE_NODES = 50_000;
const MAX_DEPTH = 256;
/** ... and stops walking (plain wrappers included) here. */
const MAX_VISITS = 200_000;
/** A diff is sent within this long even when animation frames stop (a
 * hidden surface). */
const FALLBACK_MS = 250;
const EVENTS = ["input", "change", "focusin", "focusout", "scroll", "selectionchange", "toggle"];

export function startProvider(opts: ProviderOptions): Provider {
  return new WebProvider(opts);
}

const clamp = (n: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, Math.floor(n)));

class WebProvider implements Provider {
  private seq = 0;
  private on = false;
  private stopped = false;
  private last: Tree | null = null;
  private due = false;
  private raf = 0;
  private timer = 0;
  private mo: MutationObserver | null = null;
  private ro: ResizeObserver | null = null;
  private unverbs: (() => void) | null = null;
  /** Verbs registered since the host last got the descriptors. */
  private newVerbs: ActionDescriptorJson[] = [];
  private readonly invoker: Invoker;
  private readonly builder = new TreeBuilder();
  private readonly root: Element;
  private readonly maxBytes: number;
  private readonly maxNodes: number;
  private readonly viewportRows: number;
  private readonly busy: Settle;
  private readonly outside: boolean;
  /** Shadow roots whose changes are watched. */
  private watched = new WeakSet<ShadowRoot>();

  constructor(private readonly opts: ProviderOptions) {
    this.root = opts.root ?? document.body;
    this.outside = opts.outside === true;
    this.maxBytes = clamp(opts.maxPartBytes ?? MAX_PART_BYTES, 8 * 1024, MAX_PART_BYTES);
    this.maxNodes = clamp(opts.maxPartNodes ?? MAX_PART_NODES, 1, MAX_PART_NODES);
    this.viewportRows = Math.max(0, opts.viewportRows ?? VIEWPORT_ROWS);
    this.busy = new Settle(this.root, (busy) => {
      if (this.on) this.emit({ kind: "settle", busy });
    });
    this.invoker = new Invoker(
      {
        element: (id) => this.element(id),
        seq: () => this.seq,
        flush: () => this.flush(),
        stopped: () => this.stopped,
        root: () => this.root,
      },
      this.outside,
    );
  }

  invoke(inv: PapPageInvoke, expect?: InvokeExpect): Promise<PapPageResult> {
    return this.invoker.invoke(inv, expect);
  }

  /** The element of node `id` as the host knows it (the last frames sent),
   * if it is still in the page. */
  private element(id: number): Element | undefined {
    const el = this.last?.els.get(id);
    if (!el || !el.isConnected) return undefined;
    return this.root.contains(el) || (this.outside && flatContains(this.root, el)) ? el : undefined;
  }

  observed(on: boolean) {
    if (this.stopped || on === this.on) return;
    this.on = on;
    if (on) {
      this.listen();
      this.snapshot();
      // Busy, if it is, after the snapshot.
      this.busy.watch(true);
    } else {
      this.busy.watch(false);
      this.unlisten();
      this.cancel();
      this.last = null;
    }
  }

  snapshot() {
    if (!this.on) return;
    this.cancel();
    const next = this.build();
    if (!next) return;
    this.retire(next);
    this.sending(() => this.sendSnapshot(next));
    this.last = next;
  }

  /** Sends a batch. If the host's send throws part way, the host's copy is
   * unknown: the next change goes as a fresh snapshot, never as diffs or
   * text deltas on top of a copy that missed frames. */
  private sending(batch: () => void) {
    try {
      batch();
    } catch (e) {
      this.last = null;
      throw e;
    }
  }

  settle(busy: boolean) {
    if (this.stopped) return;
    this.busy.say(busy);
  }

  stop() {
    this.observed(false);
    this.stopped = true;
  }

  private readonly schedule = () => {
    if (!this.on || this.due) return;
    this.due = true;
    this.raf = requestAnimationFrame(this.flush);
    this.timer = window.setTimeout(this.flush, FALLBACK_MS);
  };

  private cancel() {
    if (!this.due) return;
    this.due = false;
    cancelAnimationFrame(this.raf);
    clearTimeout(this.timer);
  }

  private readonly flush = () => {
    this.cancel();
    if (!this.on) return;
    const next = this.build();
    if (!next) return;
    const prev = this.last;
    this.retire(next);
    this.sending(() => {
      if (prev) for (const f of this.diff(prev, next)) this.emit(f);
      else this.sendSnapshot(next);
    });
    this.last = next;
  };

  /** What the MutationObserver watches: on an outside page, old attribute
   * values too, so a field that was a password a moment ago stays secure. */
  private watch(): MutationObserverInit {
    return { subtree: true, childList: true, attributes: true, characterData: true, ...(this.outside ? { attributeOldValue: true } : {}) };
  }

  /** An outside page changed: a field it just took out of password stays
   * secure for good, before any walk reads it. */
  private readonly changed = (records: MutationRecord[]) => {
    for (const r of records) if (wasSecret(r)) markSecure(r.target as Element);
    this.schedule();
  };

  private listen() {
    this.mo = new MutationObserver(this.outside ? this.changed : this.schedule);
    this.mo.observe(this.root, this.watch());
    const doc = this.root.ownerDocument;
    for (const e of EVENTS) doc.addEventListener(e, this.schedule, { capture: true, passive: true });
    doc.addEventListener("click", this.pressed, { capture: true, passive: true });
    window.addEventListener("resize", this.schedule, { passive: true });
    this.observeFrame();
    this.newVerbs = [];
    this.unverbs = onVerbsChanged((d) => {
      if (d) this.newVerbs.push(d);
      this.schedule();
    });
  }

  /** A page in a frame (an Office tab) is told nothing when the frame is
   * hidden or shown: no event, no resize. The frame's own page sees it, so its
   * observer is used. The diff goes at once, not on the next animation frame
   * (a hidden page may get none): until it does, the host has this page's
   * nodes where another page now shows. */
  private observeFrame() {
    const frame = window.frameElement;
    const Observer = frame?.ownerDocument.defaultView?.ResizeObserver;
    if (!frame || !Observer) return;
    this.ro = new Observer(() => {
      // Taken out of its page (the tab closed): there is no page to read.
      if (frame.isConnected) this.flush();
    });
    this.ro.observe(frame);
  }

  private unlisten() {
    this.mo?.disconnect();
    this.mo = null;
    this.watched = new WeakSet();
    this.ro?.disconnect();
    this.ro = null;
    const doc = this.root.ownerDocument;
    for (const e of EVENTS) doc.removeEventListener(e, this.schedule, { capture: true });
    doc.removeEventListener("click", this.pressed, { capture: true });
    window.removeEventListener("resize", this.schedule);
    this.unverbs?.();
    this.unverbs = null;
    this.newVerbs = [];
  }

  /** A walk of the page, cut to what fits PAP's frames: the copy kept in
   * `last` is exactly what the host holds. */
  private build(): Tree | null {
    try {
      const t = this.builder.build(
        this.root,
        {
          viewportRows: this.viewportRows,
          maxNodes: MAX_TREE_NODES,
          maxVisits: MAX_VISITS,
          maxDepth: MAX_DEPTH,
        },
        this.outside,
      );
      fitTree(t, this.maxBytes);
      // An outside page's open shadow roots change out of the root's sight.
      for (const sr of t.shadows) {
        if (this.mo && !this.watched.has(sr)) {
          this.watched.add(sr);
          this.mo.observe(sr, this.watch());
        }
      }
      return t;
    } catch (e) {
      // A bug here must not break the app; the next change tries again.
      console.error("pap: could not read the page", e);
      return null;
    }
  }

  /** Elements that left the tree give up their ids for good. */
  private retire(next: Tree) {
    if (!this.last) return;
    for (const [id, el] of this.last.els) if (!next.byId.has(id)) this.builder.retire(el);
  }

  /** The page's open documents; a bug in the app's list costs only the list. */
  private documents(): string[] {
    try {
      const d = this.opts.documents?.() ?? [];
      return Array.isArray(d) ? d.filter((t) => typeof t === "string" && t !== "") : [];
    } catch (e) {
      console.error("pap: could not list the open documents", e);
      return [];
    }
  }

  /** The person pressed something: the nearest node the host has, by them.
   * Only a trusted click counts; nothing is said of where it was. */
  private readonly pressed = (e: Event) => {
    if (!this.on || this.stopped || !e.isTrusted) return;
    const node = this.nodeOf(e.target);
    if (node === undefined) return;
    try {
      this.emit({ kind: "activated", node, byUser: true });
    } catch (err) {
      // The host's copy is unknown now: the next change goes as a snapshot.
      this.last = null;
      console.error("pap: could not send a press", err);
    }
  };

  /** The node of `target`, or of the nearest element around it, in what the
   * host holds (the last frames sent). */
  private nodeOf(target: EventTarget | null): number | undefined {
    const t = this.last;
    if (!t) return undefined;
    let el: Element | null =
      target instanceof Element ? target : target instanceof Node ? target.parentElement : null;
    for (; el && this.root.contains(el); el = el.parentElement) {
      const id = this.builder.peek(el);
      if (id !== undefined && t.els.get(id) === el) return id;
    }
    return undefined;
  }

  /** A frame the host's send refused keeps no seq. */
  private emit(f: OutFrame) {
    const seq = this.seq + 1;
    this.opts.send({ seq, ...f } as PapPageFrame);
    this.seq = seq;
  }

  private sendSnapshot(t: Tree) {
    const actions = verbDescriptors();
    const documents = this.documents();
    const frames = splitSnapshot({ root: t.root, nodes: t.order.map(wire), focus: t.focus, actions, documents }, this.maxBytes, this.maxNodes);
    this.newVerbs = [];
    for (const f of frames) this.emit(f);
  }

  /**
   * The frames that take the host from `prev` to `next`, as consecutive diff
   * frames when one would pass PAP's limits (scrolling moves every node's
   * bounds). Each frame leaves the host a consistent tree:
   *
   * 1. text deltas of nodes the host has;
   * 2. new nodes, children before parents, so no list names a node the host
   *    lacks;
   * 3. changed nodes (a parent's new children list among them);
   * 4. removed nodes that a survivor moved out of, with only their removed
   *    children, so removing them takes no survivor along;
   * 5. the removed ids (the tops of removed subtrees) and focus;
   * 6. the text deltas of new nodes with long values.
   */
  private diff(prev: Tree, next: Tree): OutFrame[] {
    const gone = new Set<number>();
    for (const id of prev.byId.keys()) if (!next.byId.has(id)) gone.add(id);
    const removed = [...gone].filter((id) => !gone.has(prev.parent.get(id) ?? 0));
    const limit = longLimit(this.maxBytes);
    const before: OutFrame[] = [];
    const after: OutFrame[] = [];
    const added: PapPageNode[] = [];
    const changed: PapPageNode[] = [];
    for (const n of next.order) {
      const o = prev.byId.get(n.id);
      if (!o) {
        const w = wire(n);
        const text = n.value?.text;
        if (text !== undefined && jsonStringBytes(text) > limit) {
          w.value = { text: "" };
          after.push(...deltaFrames(n.id, 0, 0, text, this.maxBytes));
        }
        added.push(w);
        continue;
      }
      const u = changes(o, n);
      const ov = o.value?.text;
      const nv = n.value?.text;
      if (!sameValue(o.value, n.value)) {
        if (ov !== undefined && nv !== undefined) {
          const e = textDelta(ov, nv)!;
          before.push(...deltaFrames(n.id, e.start, e.deleteLen, e.insert, this.maxBytes));
        } else if (nv !== undefined && jsonStringBytes(nv) > limit) {
          u.value = { text: "" };
          after.push(...deltaFrames(n.id, 0, 0, nv, this.maxBytes));
        } else {
          u.value = n.value ?? {};
        }
      }
      if (Object.keys(u).length > 1) changed.push(u);
    }
    const detach: PapPageNode[] = [];
    for (const id of gone) {
      const kids = prev.byId.get(id)!.children;
      if (kids.some((c) => !gone.has(c))) detach.push({ id, children: kids.filter((c) => gone.has(c)) });
    }
    added.reverse();
    const focus = next.focus !== prev.focus ? next.focus : undefined;
    const actions = this.newVerbs;
    this.newVerbs = [];
    const out: OutFrame[] = [...before];
    if (added.length || changed.length || detach.length || removed.length || focus !== undefined || actions.length) {
      out.push(...splitDiff([...added, ...changed, ...detach], removed, focus, this.maxBytes, this.maxNodes, actions));
    }
    out.push(...after);
    return out;
  }
}

/** The fields of `n` that differ from `o` (value aside), defaults sent as
 * "", 0, [], {} or a zero rect: an upsert has no other way to unset. */
function changes(o: FullNode, n: FullNode): PapPageNode {
  const u: PapPageNode = { id: n.id };
  if (o.key !== n.key) u.key = n.key;
  if (o.role !== n.role) u.role = n.role;
  if (o.roleRaw !== n.roleRaw) u.roleRaw = n.roleRaw;
  if (o.name !== n.name) u.name = n.name;
  if (o.description !== n.description) u.description = n.description;
  if (o.states !== n.states) u.states = n.states;
  const ob = o.bounds;
  const nb = n.bounds;
  if (ob.x !== nb.x || ob.y !== nb.y || ob.w !== nb.w || ob.h !== nb.h) u.bounds = nb;
  if (!sameList(o.children, n.children)) u.children = n.children;
  if (!sameList(o.actions, n.actions)) u.actions = n.actions;
  if (JSON.stringify(o.relations) !== JSON.stringify(n.relations)) u.relations = n.relations;
  if (JSON.stringify(o.text) !== JSON.stringify(n.text)) u.text = n.text ?? {};
  if (o.rowCount !== n.rowCount) u.rowCount = n.rowCount;
  return u;
}

function sameList(a: number[], b: number[]): boolean {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return false;
  return true;
}

function sameValue(a: PapValueJson | undefined, b: PapValueJson | undefined): boolean {
  return a?.text === b?.text && a?.number === b?.number;
}
