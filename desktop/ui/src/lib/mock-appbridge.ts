// A stand-in for the app host (pikko-app), for UI tests only (never bundled
// into an app page). tests/harness.ts bundles this file and installs it before
// the page's own scripts: it plays WebKit's `pikko` message handler, records
// every call the page makes, and answers the Calculator's calls the way the
// real backend does (the real one is Rust: pikko_apps_core::calc, tested in
// Rust and in the rig). It is deliberately small: a sum parser, the grouping,
// the unit tables and a 30-row history, enough to drive the page.
import type { AppCall } from "../gen/apps/AppCall";
import type { AppEnvelope } from "../gen/apps/AppEnvelope";
import type { CalcState } from "../gen/apps/CalcState";
import type { ConvCategory } from "../gen/apps/ConvCategory";
import type { HistoryRow } from "../gen/apps/HistoryRow";
import type { JobEnd } from "../gen/apps/JobEnd";
import type { JobView } from "../gen/apps/JobView";
import type { NotesSummary } from "../gen/apps/NotesSummary";
import type { Recovered } from "../gen/apps/Recovered";
import type { UnitGroup } from "../gen/apps/UnitGroup";
import type { ZipView } from "../gen/apps/ZipView";
import { cellRef } from "../apps/sheets/types";

export interface MockNote {
  id: string;
  body: string;
  pinned: boolean;
  /** Unix seconds. */
  updated: number;
  /** What a start-up recovery replaced. */
  backup?: string;
}

/** Sheets: one workbook the host holds, for the PAP tests. */
export interface MockBook {
  /** The file's name, e.g. "Marks.pikkosheet". */
  name: string;
  /** The file it is in, as `sheets_current` names it. */
  token?: string;
  /** What was typed in each cell of sheet 0 ("Sheet1"), by A1 name; an empty cell has none. */
  cells: Record<string, string>;
  /** Sheet 0's number formats by A1 name (a cell without one is "general";
   * a formatted cell is sent even when empty). */
  formats?: Record<string, string>;
  /** The sheets after sheet 0. */
  others?: { name: string; cells: Record<string, string>; charts?: number }[];
  /** How many charts sheet 0 has. */
  charts?: number;
  /** What `sheets_look` says (default "off"). */
  look?: "off" | "same" | "ask";
  /** How long each `sheets_window` takes to answer, in ms. */
  windowDelayMs?: number;
}

/** Files: one item the host has. Tokens are 32 hex characters, as the
 * host's are; a renamed item gets a new token (the host forgets the old). */
export interface MockItem {
  token: string;
  name: string;
  /** The folder it is in; null for a place (Home). */
  parent: string | null;
  is_dir: boolean;
}

/** Files: a zip, and what the host says about it. */
export interface MockZip {
  /** The answer to a look: what is inside, or why it can't be opened. */
  inside: ZipView | { err: string };
  /** What is asked before its files are taken out, until `anyway`. */
  ask?: string;
  /** Why its files can't be taken out, when they can't. */
  refuse?: string;
  /** The person closes the folder dialog of "Extract to…". */
  closed?: boolean;
}

/** Files: what the host has. Every `files_*` call works on it, when set. */
export interface MockFs {
  /** Sidebar places, each a folder among `items` (Home first). */
  places: { id: string; label: string; token: string }[];
  items: MockItem[];
  /** What was moved to the Bin, newest last. */
  bin: MockItem[];
  /** The tokens `files_open` opened in another program. */
  opened: string[];
  /** What `files_drives` lists (none when unset). */
  drives?: { label: string; token: string; mounted: boolean; removable: boolean; network: boolean }[];
  /** The zips, by token. One that isn't among `items` is in a place Files can't show. */
  zips?: Record<string, MockZip>;
  /** What `files_jobs` says: a test sets these and sends the `files_jobs` event. */
  jobs?: JobView[];
  /** Each result is given once, as the host does. */
  ended?: JobEnd[];
  /** The token of what each job made, for its Undo. */
  made?: Record<number, string>;
}

export interface MockApp {
  /** Notes: the files the host has (see answer(), the notes_* calls). */
  notes: MockNote[];
  bin: MockNote[];
  /** What `notes_list` says start-up recovery kept (said once). */
  recovered: Recovered[];
  /** What `notes_summarise` answers; the default is a plain answer from this device. */
  summary: NotesSummary | null;
  /** Every call's body, in the order the page made them. */
  calls: AppCall[];
  /** The tab each call named (Office), in the same order; undefined for none. */
  tabs: (number | undefined)[];
  /** What the host keeps for the page: `calc_load_state`'s state. */
  saved: CalcState | null;
  /** "western" or "indian" (LC_NUMERIC). */
  grouping: "western" | "indian";
  history: HistoryRow[];
  /** Canned answers by call name (Settings' pages): a value, or a host
   * refusal as `{ err: "words" }`. A call with none falls through to the
   * Calculator and Notes answers, else null. */
  replies: Record<string, unknown>;
  /** How long the answer to a call takes to reach the page, by call name
   * (ms): the host did it at once. */
  delays: Record<string, number>;
  /** Sheets: the workbook every `sheets_*` call works on, when set. */
  book: MockBook | null;
  /** The files exports made beside their document, by name. */
  made: string[];
  /** Files: the folders and files the host has, when set. */
  fs: MockFs | null;
  clear(): void;
}

declare global {
  interface Window {
    __mockApp?: MockApp;
  }
}

const U = (pairs: [string, string][]) => pairs.map(([id, label]) => ({ id, label }));
const UNITS: UnitGroup[] = [
  { category: "length", units: U([["mm", "Millimetres"], ["cm", "Centimetres"], ["m", "Metres"], ["km", "Kilometres"], ["in", "Inches"], ["ft", "Feet"], ["mi", "Miles"]]) },
  { category: "mass", units: U([["g", "Grams"], ["kg", "Kilograms"], ["t", "Tonnes"], ["oz", "Ounces"], ["lb", "Pounds"]]) },
  { category: "temperature", units: U([["C", "Celsius"], ["F", "Fahrenheit"], ["K", "Kelvin"]]) },
  { category: "volume", units: U([["ml", "Millilitres"], ["l", "Litres"], ["m3", "Cubic metres"], ["tsp", "Teaspoons"], ["cup", "Cups"], ["gal", "US gallons"]]) },
  { category: "area", units: U([["cm2", "Square centimetres"], ["m2", "Square metres"], ["km2", "Square kilometres"], ["ft2", "Square feet"], ["ac", "Acres"], ["ha", "Hectares"]]) },
  { category: "speed", units: U([["m/s", "Metres per second"], ["km/h", "Kilometres per hour"], ["mph", "Miles per hour"], ["kn", "Knots"]]) },
  { category: "data", units: U([["B", "Bytes"], ["kB", "Kilobytes"], ["MB", "Megabytes"], ["GB", "Gigabytes"], ["TB", "Terabytes"], ["KiB", "Kibibytes"], ["MiB", "Mebibytes"], ["GiB", "Gibibytes"], ["TiB", "Tebibytes"]]) },
];
const FACTORS: Record<string, Record<string, number>> = {
  length: { mm: 0.001, cm: 0.01, m: 1, km: 1000, in: 0.0254, ft: 0.3048, mi: 1609.344 },
  mass: { g: 0.001, kg: 1, t: 1000, oz: 0.028349523125, lb: 0.45359237 },
  volume: { ml: 0.001, l: 1, m3: 1000, tsp: 0.00492892159375, cup: 0.2365882365, gal: 3.785411784 },
  area: { cm2: 0.0001, m2: 1, km2: 1e6, ft2: 0.09290304, ac: 4046.8564224, ha: 10000 },
  speed: { "m/s": 1, "km/h": 1 / 3.6, mph: 0.44704, kn: 1852 / 3600 },
  data: { B: 1, kB: 1e3, MB: 1e6, GB: 1e9, TB: 1e12, KiB: 1024, MiB: 1048576, GiB: 1073741824, TiB: 1099511627776 },
};

class CalcErr extends Error {}
const DIV0 = "Cannot divide by zero";
const SYNTAX = "That isn't a sum I can read";
const DOMAIN = "That has no answer";

/** The engine's grammar in a few lines (the real one is pikko_apps_core::calc). */
function evaluate(src: string, scientific: boolean, degrees: boolean): number {
  const toks = src.match(/\d+\.?\d*|\.\d+|[a-z]+|π|[+\-−×÷*/^()!%]/g);
  if (!toks || toks.join("").length !== src.replace(/\s/g, "").length) throw new CalcErr(SYNTAX);
  let i = 0;
  const peek = () => toks[i];
  const next = () => toks[i++];
  const rad = (x: number) => (degrees ? (x * Math.PI) / 180 : x);
  const deg = (x: number) => (degrees ? (x * 180) / Math.PI : x);
  const FN: Record<string, (x: number) => number> = {
    sin: (x) => Math.sin(rad(x)), cos: (x) => Math.cos(rad(x)), tan: (x) => Math.tan(rad(x)),
    asin: (x) => deg(Math.asin(x)), acos: (x) => deg(Math.acos(x)), atan: (x) => deg(Math.atan(x)),
    ln: Math.log, log: Math.log10, exp: Math.exp, sqrt: Math.sqrt,
  };
  function expr(): number {
    let v = term();
    for (;;) {
      const t = peek();
      if (t === "+") { next(); v += term(); }
      else if (t === "-" || t === "−") { next(); v -= term(); }
      else return v;
    }
  }
  function term(): number {
    let v = unary();
    for (;;) {
      const t = peek();
      if (t === "*" || t === "×") { next(); v *= unary(); }
      else if (t === "/" || t === "÷") { next(); const d = unary(); if (d === 0) throw new CalcErr(DIV0); v /= d; }
      else return v;
    }
  }
  function unary(): number {
    const t = peek();
    if (t === "-" || t === "−") { next(); return -unary(); }
    if (t === "+") { next(); return unary(); }
    return power();
  }
  function power(): number {
    const b = postfix();
    if (peek() === "^") { next(); return b ** unary(); }
    return b;
  }
  function postfix(): number {
    let v = atom();
    for (;;) {
      if (peek() === "!") { next(); if (v < 0 || v > 170 || !Number.isInteger(v)) throw new CalcErr(DOMAIN); let f = 1; for (let k = 2; k <= v; k++) f *= k; v = f; }
      else if (peek() === "%") { next(); v /= 100; }
      else return v;
    }
  }
  function atom(): number {
    const t = next();
    if (t === undefined) throw new CalcErr(SYNTAX);
    if (/^[\d.]/.test(t)) return Number.parseFloat(t);
    if (t === "(") { const v = expr(); if (next() !== ")") throw new CalcErr(SYNTAX); return v; }
    if (t === "π") return Math.PI;
    if (t === "e") return Math.E;
    const f = FN[t];
    if (f && scientific && next() === "(") { const v = expr(); if (next() !== ")") throw new CalcErr(SYNTAX); const r = f(v); if (!Number.isFinite(r)) throw new CalcErr(DOMAIN); return r; }
    throw new CalcErr(SYNTAX);
  }
  const v = expr();
  if (i !== toks.length) throw new CalcErr(SYNTAX);
  if (!Number.isFinite(v)) throw new CalcErr(DOMAIN);
  return v;
}

function group(int: string, g: "western" | "indian"): string {
  let out = "";
  for (let k = 0; k < int.length; k++) {
    const rem = int.length - k;
    if (k > 0 && (g === "western" ? rem % 3 === 0 : rem === 3 || (rem > 3 && (rem - 3) % 2 === 0))) out += ",";
    out += int[k];
  }
  return out;
}

function format(v: number, g: "western" | "indian"): string {
  if (v === 0) return "0";
  const s = String(Number.parseFloat(Math.abs(v).toPrecision(12)));
  if (s.includes("e")) return (v < 0 ? "-" : "") + s;
  const [int, frac] = s.split(".");
  return (v < 0 ? "-" : "") + group(int!, g) + (frac ? `.${frac}` : "");
}

function convert(category: ConvCategory, from: string, to: string, value: string): number | null {
  const t = value.replace(/[,\s]/g, "");
  if (t === "") return null;
  if (!/^-?(\d+\.?\d*|\.\d+)$/.test(t)) throw new CalcErr(SYNTAX);
  const v = Number.parseFloat(t);
  if (category === "temperature") {
    const k = from === "C" ? v + 273.15 : from === "F" ? ((v - 32) * 5) / 9 + 273.15 : v;
    const r = to === "C" ? k - 273.15 : to === "F" ? ((k - 273.15) * 9) / 5 + 32 : k;
    return Math.round(r * 1e9) / 1e9;
  }
  const f = FACTORS[category]!;
  if (f[from] === undefined || f[to] === undefined) throw new CalcErr(SYNTAX);
  return (v * f[from]!) / f[to]!;
}

const mock: MockApp = {
  notes: [],
  bin: [],
  recovered: [],
  summary: null,
  calls: [],
  tabs: [],
  saved: null,
  grouping: "indian",
  history: [],
  replies: {},
  delays: {},
  book: null,
  made: [],
  fs: null,
  clear() {
    mock.calls.length = 0;
    mock.tabs.length = 0;
  },
};

class HostErr extends Error {}

const ITEM = /^(\s*)- \[( |x|X)\] /;

function titleOf(body: string): string {
  const line = body.split("\n").map((l) => l.trim()).find((l) => l !== "");
  return [...(line ?? "")].slice(0, 80).join("");
}

function noteView(n: MockNote) {
  return { id: n.id, body: n.body, pinned: n.pinned, updated: n.updated, backup: n.backup ?? null };
}

function noteOf(id: string): MockNote {
  const n = mock.notes.find((x) => x.id === id);
  if (!n) throw new HostErr("That note isn't there any more.");
  return n;
}

const A1 = /^([A-Z]+)(\d+)$/;

/** A cell of the mock workbook as the module sends it (shown as typed). */
function cellData(sheet: number, row: number, col: number, input: string, fmt = "general") {
  const kind = input === "" ? "empty" : /^-?\d+(\.\d+)?$/.test(input) ? "num" : "text";
  return { sheet, row, col, shown: input, input, fmt, bold: false, kind };
}

function sheetCells(book: MockBook, sheet: number): Record<string, string> {
  return sheet === 0 ? book.cells : (book.others?.[sheet - 1]?.cells ?? {});
}

/** The cells of a sheet the module has: typed in, or (sheet 0) formatted. */
function bookCells(book: MockBook, sheet: number): { row: number; col: number; input: string; fmt: string }[] {
  const cells = sheetCells(book, sheet);
  const formats = sheet === 0 ? (book.formats ?? {}) : {};
  const names = new Set([...Object.keys(cells), ...Object.keys(formats)]);
  return [...names].map((name) => {
    const m = A1.exec(name)!;
    let col = 0;
    for (const ch of m[1]!) col = col * 26 + (ch.charCodeAt(0) - 64);
    return { row: Number(m[2]) - 1, col: col - 1, input: cells[name] ?? "", fmt: formats[name] ?? "general" };
  });
}

function setCell(book: MockBook, sheet: number, row: number, col: number, input: string) {
  const name = cellRef(row, col);
  const cells = sheetCells(book, sheet);
  if (input === "") delete cells[name];
  else cells[name] = input;
  return cellData(sheet, row, col, input, sheet === 0 ? (book.formats?.[name] ?? "general") : "general");
}

/** The workbook each tab holds, by the tab's number: another number each time
 * one is opened or made, as the host names them. */
const bookIds = new Map<number | undefined, number>();
let nextBook = 1;

/** The Sheets calls, answered from `mock.book` (null: not a Sheets call). */
function answerBook(book: MockBook, body: AppCall): { ok: unknown } | null {
  const base = book.name.replace(/\.[^.]*$/, "");
  const tab = mock.tabs.at(-1);
  if (/^sheets_(open|new|take_theirs|recover_take)$/.test(body.call) || !bookIds.has(tab)) bookIds.set(tab, nextBook++);
  const id = bookIds.get(tab)!;
  const args: object = "args" in body ? body.args : {};
  if ("book" in args && args.book !== id) throw new HostErr("Another workbook is open in this window now, so I left it as it is.");
  switch (body.call) {
    case "sheets_current":
    case "sheets_new":
    case "sheets_take_theirs":
    case "sheets_recover_take":
    case "sheets_open": {
      const names = ["Sheet1", ...(book.others ?? []).map((o) => o.name)];
      const sheets = names.map((name, i) => {
        const cells = bookCells(book, i);
        return { name, rows: Math.max(0, ...cells.map((c) => c.row + 1)), cols: Math.max(0, ...cells.map((c) => c.col + 1)) };
      });
      const file = body.call === "sheets_current" && book.token ? { token: book.token } : {};
      return { ok: { open: true, book: id, name: book.name, saved: true, dirty: false, sheets, ...file } };
    }
    case "sheets_window": {
      const a = body.args;
      const cells = bookCells(book, a.sheet)
        .filter((c) => c.row >= a.row0 && c.row < a.row0 + Math.min(a.rows, 60) && c.col >= a.col0 && c.col < a.col0 + Math.min(a.cols, 30))
        .map((c) => cellData(a.sheet, c.row, c.col, c.input, c.fmt));
      return { ok: { sheet: a.sheet, row0: a.row0, col0: a.col0, cells } };
    }
    case "sheets_set_cell":
      return { ok: { cells: [setCell(book, body.args.sheet, body.args.row, body.args.col, body.args.input)] } };
    case "sheets_apply":
      if (body.args.edits.length > 500) throw new HostErr("That is too many changes at once.");
      return { ok: { cells: body.args.edits.map((e) => setCell(book, body.args.sheet, e.row, e.col, e.input)) } };
    case "sheets_save":
      return { ok: { name: book.name } };
    case "sheets_export":
      mock.made.push(`${base}.${body.args.format}`);
      return { ok: { name: `${base}.${body.args.format}` } };
    case "sheets_look":
      return { ok: { state: book.look ?? "off" } };
    case "sheets_recover_find":
      return { ok: { found: false } };
    case "sheets_charts":
    {
      const n = body.args.sheet === 0 ? (book.charts ?? 0) : (book.others?.[body.args.sheet - 1]?.charts ?? 0);
      return { ok: { charts: Array.from({ length: n }, () => ({ kind: "bar", title: "Marks", anchor: [0, 3], series: [] })) } };
    }
    case "sheets_autosave":
      return { ok: null };
  }
  return null;
}

/** A fresh token: 32 hex characters, as the host mints them. */
function newToken(): string {
  return crypto.randomUUID().replace(/-/g, "");
}

function itemOf(fs: MockFs, token: string): MockItem {
  const it = fs.items.find((x) => x.token === token);
  if (!it) throw new HostErr("That isn't there any more.");
  return it;
}

function entryOf(it: MockItem) {
  const ext = /\.([a-z0-9]+)$/i.exec(it.name)?.[1]?.toLowerCase();
  const kind = it.is_dir ? "folder" : ext === "pdf" ? "pdf" : ext === "txt" ? "text" : ext === "docx" ? "document" : ext === "zip" ? "archive" : "other";
  return { token: it.token, name: it.name, kind, size: it.is_dir ? 0 : 1200, modified: 1_700_000_000, is_dir: it.is_dir, hidden: it.name.startsWith("."), link_outside: false };
}

/** The Files calls, answered from `mock.fs` (null: not a Files call). */
function answerFs(fs: MockFs, body: AppCall): { ok: unknown } | null {
  const crumbs = (token: string) => {
    const out: { label: string; token: string }[] = [];
    for (let it: MockItem | undefined = itemOf(fs, token); it; it = it.parent === null ? undefined : itemOf(fs, it.parent)) {
      out.unshift({ label: it.name, token: it.token });
    }
    return out;
  };
  const unique = (parent: string, name: string) => {
    const taken = (n: string) => fs.items.some((x) => x.parent === parent && x.name === n);
    if (!taken(name)) return name;
    for (let i = 2; ; i++) if (!taken(`${name} (${i})`)) return `${name} (${i})`;
  };
  const named = (name: string) => {
    if (name.trim() === "" || name.includes("/") || name === "." || name === "..") throw new HostErr("That name can't be used.");
  };
  const zipOf = (token: string): MockZip => {
    const zip = fs.zips?.[token];
    if (!zip) throw new HostErr("That isn't there any more.");
    return zip;
  };
  switch (body.call) {
    case "files_places":
      return { ok: fs.places.map((p) => ({ ...p, kind: p.id === "home" ? "home" : "documents" })) };
    case "files_drives":
      return { ok: fs.drives ?? [] };
    case "files_bin_list":
      return { ok: { items: fs.bin.map((b) => ({ token: b.token, name: b.name, original_dir: "~", deleted_at: null, goes_in_days: 30 })), moved: [] } };
    case "files_list": {
      // A file's token lists the folder it is in.
      const it = itemOf(fs, body.args.token);
      const dir = it.is_dir ? it : itemOf(fs, it.parent!);
      return { ok: { crumbs: crumbs(dir.token), entries: fs.items.filter((x) => x.parent === dir.token).map(entryOf), next_offset: null } };
    }
    case "files_preview":
      if (fs.zips?.[itemOf(fs, body.args.token).token]) return { ok: { kind: "zip" } };
      return { ok: { kind: "none", reason: "No preview." } };
    case "files_open": {
      const it = itemOf(fs, body.args.token);
      if (it.is_dir) return { ok: { kind: "folder" } };
      if (fs.zips?.[it.token]) return { ok: { kind: "zip" } };
      fs.opened.push(it.token);
      return { ok: { kind: "opened" } };
    }
    case "files_new_folder": {
      const dir = itemOf(fs, body.args.parent);
      if (!dir.is_dir) throw new HostErr("That isn't a folder.");
      named(body.args.name);
      const it: MockItem = { token: newToken(), name: unique(dir.token, body.args.name), parent: dir.token, is_dir: true };
      fs.items.push(it);
      return { ok: entryOf(it) };
    }
    case "files_rename": {
      const it = itemOf(fs, body.args.token);
      named(body.args.name);
      if (it.parent === null) throw new HostErr("That can't be renamed.");
      if (fs.items.some((x) => x !== it && x.parent === it.parent && x.name === body.args.name)) {
        throw new HostErr("Something with that name is already there.");
      }
      const now: MockItem = { ...it, token: newToken(), name: body.args.name };
      fs.items = fs.items.map((x) => (x === it ? now : x.parent === it.token ? { ...x, parent: now.token } : x));
      return { ok: entryOf(now) };
    }
    case "files_trash": {
      let count = 0;
      for (const t of body.args.tokens) {
        const it = fs.items.find((x) => x.token === t);
        if (!it || it.parent === null) continue;
        fs.items = fs.items.filter((x) => x !== it);
        fs.bin.push(it);
        count++;
      }
      return { ok: { message: count === 1 ? "Moved 1 item to the Bin." : `Moved ${count} items to the Bin.`, count, failed: body.args.tokens.length - count, undoable: count > 0 } };
    }
    case "files_zip_look": {
      const { inside } = zipOf(body.args.token);
      if ("err" in inside) throw new HostErr(inside.err);
      return { ok: inside };
    }
    case "files_zip_extract":
    case "files_zip_extract_to": {
      const zip = zipOf(body.args.token);
      if (zip.refuse !== undefined) throw new HostErr(zip.refuse);
      if (zip.ask !== undefined && !body.args.anyway) return { ok: { kind: "ask", message: zip.ask } };
      return { ok: { kind: body.call === "files_zip_extract_to" && zip.closed ? "cancelled" : "started" } };
    }
    case "files_jobs": {
      const ended = fs.ended ?? [];
      fs.ended = [];
      fs.made ??= {};
      for (const e of ended) if (e.made) fs.made[e.job] = e.made.token;
      return { ok: { jobs: fs.jobs ?? [], ended } };
    }
    case "files_job_cancel":
      fs.jobs = (fs.jobs ?? []).map((j) => (j.job === body.args.job ? { ...j, state: "stopping" } : j));
      return { ok: null };
    case "files_job_undo": {
      const it = itemOf(fs, fs.made?.[body.args.job] ?? "");
      fs.items = fs.items.filter((x) => x !== it);
      fs.bin.push(it);
      return { ok: { message: "Undone.", count: 1, failed: 0, undoable: false } };
    }
  }
  return null;
}

/** The document or deck each tab holds, by the tab's number; another number
 * each time one is opened or made, as the host names them. */
const docIds = new Map<number | undefined, number>();
let nextDoc = 1;

/** `answer`, with the host's rule for Docs and Slides: a call for a document
 * the tab doesn't hold any more is refused, and does nothing. */
function answerDoc(body: AppCall): unknown {
  const tab = mock.tabs.at(-1);
  const args: object = "args" in body ? body.args : {};
  if (/^(docs|slides)_/.test(body.call) && "doc" in args && args.doc !== (docIds.get(tab) ?? 0)) {
    const kind = body.call.startsWith("docs") ? "document" : "deck";
    const what = body.call.endsWith("_add_image") ? "the picture wasn't added" : "nothing was saved";
    throw new HostErr(`Another ${kind} is open here now, so ${what}.`);
  }
  const r = answer(body);
  if (/^(docs|slides)_/.test(body.call) && r && typeof r === "object" && "body_url" in r) {
    docIds.set(tab, nextDoc++);
    return { ...r, doc: docIds.get(tab) };
  }
  return r;
}

function answer(body: AppCall): unknown {
  if (Object.prototype.hasOwnProperty.call(mock.replies, body.call)) {
    const r = mock.replies[body.call] as { err?: unknown } | null;
    if (r && typeof r === "object" && typeof r.err === "string" && Object.keys(r).length === 1) {
      throw new HostErr(r.err);
    }
    return r;
  }
  if (mock.book) {
    const r = answerBook(mock.book, body);
    if (r) return r.ok;
  }
  if (mock.fs) {
    const r = answerFs(mock.fs, body);
    if (r) return r.ok;
  }
  switch (body.call) {
    case "docs_export":
    case "slides_export": {
      const name = `Untitled.${body.args.format}`;
      mock.made.push(name);
      return { name };
    }
    case "app_ready":
      return { state: null };
    case "calc_grouping":
      return { grouping: mock.grouping };
    case "calc_load_state":
      return { state: mock.saved, units: UNITS };
    case "calc_save_state":
      mock.saved = body.args.state;
      mock.history = body.args.state.history.slice(0, 30);
      return null;
    case "calc_eval": {
      try {
        const v = evaluate(body.args.expr, body.args.mode === "scientific", body.args.angle === "degrees");
        const text = format(v, mock.grouping);
        mock.history = [{ expr: body.args.expr, result: text }, ...mock.history].slice(0, 30);
        return { text, error: null, history: mock.history };
      } catch (e) {
        return { text: "", error: e instanceof CalcErr ? e.message : SYNTAX, history: mock.history };
      }
    }
    case "calc_convert": {
      try {
        const r = convert(body.args.category, body.args.from, body.args.to, body.args.value);
        return { text: r === null ? "" : format(r, mock.grouping), error: null, history: mock.history };
      } catch (e) {
        return { text: "", error: e instanceof CalcErr ? e.message : SYNTAX, history: mock.history };
      }
    }
    case "notes_list": {
      const notes = [...mock.notes]
        .sort((a, b) => Number(b.pinned) - Number(a.pinned) || b.updated - a.updated)
        .map((n) => ({ id: n.id, title: titleOf(n.body), updated: n.updated, pinned: n.pinned }));
      const recovered = mock.recovered;
      mock.recovered = [];
      return { notes, recovered };
    }
    case "notes_get":
      return noteView(noteOf(body.args.id));
    case "notes_new": {
      const n: MockNote = { id: crypto.randomUUID(), body: "", pinned: false, updated: Math.floor(Date.now() / 1000) };
      mock.notes.push(n);
      return noteView(n);
    }
    case "notes_draft":
      noteOf(body.args.id);
      return null;
    case "notes_save": {
      const n = noteOf(body.args.id);
      n.body = body.args.body;
      n.pinned = body.args.pinned;
      n.updated = Math.floor(Date.now() / 1000);
      return noteView(n);
    }
    case "notes_delete": {
      const n = noteOf(body.args.id);
      mock.notes = mock.notes.filter((x) => x !== n);
      mock.bin.push(n);
      return null;
    }
    case "notes_restore": {
      const n = mock.bin.find((x) => x.id === body.args.id);
      if (!n) throw new HostErr("That note isn't there any more.");
      mock.bin = mock.bin.filter((x) => x !== n);
      mock.notes.push(n);
      return null;
    }
    case "notes_toggle_item": {
      const n = noteOf(body.args.id);
      n.body = n.body
        .split("\n")
        .map((l, i) => {
          const m = ITEM.exec(l);
          return i === body.args.line && m ? `${m[1]}- [${m[2] === " " ? "x" : " "}] ${l.slice(m[0].length)}` : l;
        })
        .join("\n");
      return noteView(n);
    }
    case "notes_summarise":
      noteOf(body.args.id);
      return mock.summary ?? { kind: "done", message: "Milk, eggs and bread.", place: "device" };
    case "notes_cloud_choice":
      return null;
    default:
      return null;
  }
}

window.__mockApp = mock;
window.webkit = {
  messageHandlers: {
    pikko: {
      postMessage(message: string): Promise<unknown> {
        const env = JSON.parse(message) as AppEnvelope;
        mock.calls.push(env.body);
        mock.tabs.push(env.tab);
        try {
          const ok = answerDoc(env.body);
          const delay = mock.delays[env.body.call] ?? (env.body.call === "sheets_window" ? (mock.book?.windowDelayMs ?? 0) : 0);
          if (delay > 0) return new Promise((resolve) => setTimeout(() => resolve({ id: env.id, ok, err: null }), delay));
          return Promise.resolve({ id: env.id, ok, err: null });
        } catch (e) {
          if (e instanceof HostErr) return Promise.resolve({ id: env.id, ok: null, err: e.message });
          throw e;
        }
      },
    },
  },
};
