// The add-on as a PAP provider (Task 44d): the pages of the sites the helper
// reads, as PAP trees, through the browser's guarded way in (Task 44c).
//
//   page.ts in the front tab ──port──▶ this ──native port──▶ pikko-browser-host
//                                                 (pap mode) ──▶ pikko-input-helper
//
// - A native port of its own, opened at once, says `{"type":"pap"}` first.
//   The host then waits, asleep, for the helper; while it waits nothing else
//   happens here, and no script is in any page. Firefox keeps this
//   background alive while the port is open.
// - The helper names the sites it reads (`observe`). Only then, and only in
//   the front tab of a window that isn't minimized and whose page is of one
//   of those sites, is page.js put into the page. The site goes in first
//   (expectSite): page.js does nothing at all in a document of another site.
//   Private windows are never seen: the add-on is `"incognito":
//   "not_allowed"`, so Firefox never shows it one, and a private tab is
//   skipped here too (three checks, tested with a copy Firefox lets in).
// - Each page's port is one document. What the page's script says is only
//   ever its tree, its scale and its results: the document's address, site,
//   tab and window are taken from Firefox (`sender`, `tabs`), never from a
//   message. A port Firefox doesn't vouch for (another frame, a tab not
//   asked, a site not read) is closed at once.
// - A document is told to the helper (`doc`) with its address, whether its
//   tab is in front, its zoom and its device scale, and again when any of
//   them changes. Its frames follow.
// - A tab that goes to the back, leaves the site (or its site is no longer
//   read), loads another page, moves to another window or closes stops its
//   provider, and the helper hears `gone`. `stop`, an empty `observe`, or the
//   helper going stops them all.
import type { Browser, MessageSender, Port, Tab } from "./webext";

declare const browser: Browser;

const HOST = "org.pikkoos.browser_host";
const PAGE_SCRIPT = "pap/page.js";
/** An injection's port must come within this long. */
const INJECT_WAIT_MS = 10_000;
/** The host's door (pap_page::browser::MAX_URL_BYTES). */
const MAX_URL_BYTES = 8 * 1024;
/** A native port that closed is opened again after a wait that doubles. */
const RETRY_FIRST_MS = 1_000;
const RETRY_MOST_MS = 60_000;
const RETRY_ALARM = "pap-port";

/** One document read: the page's script in one tab, on one port. */
interface Doc {
  readonly id: number;
  readonly tabId: number;
  /** Its site, as Firefox gave it when the port opened. */
  readonly origin: string;
  readonly port: Port;
  windowId: number;
  /** The page's device pixel ratio (its zoom times the screen's scale). */
  dpr: number | null;
  /** The helper has had a `doc` for it. */
  told: boolean;
  /** The page's script reads it. */
  observed: boolean;
  /** The last `doc` sent, to send only a change. */
  last: string;
  /** Tells to the helper, one at a time, in order. */
  queue: Promise<void>;
}

let helper: Port | null = null;
let retryMs = 0;
/** The sites the helper reads, as origins. */
let allowed = new Set<string>();
const docs = new Map<number, Doc>();
const byTab = new Map<number, Doc>();
/** Tabs page.js was put into, until when their port may come. */
const injecting = new Map<number, number>();
let nextDoc = 1;

/** The site of an address as Firefox gives it, written as its origin
 * (`https://host[:port]`, the host as the network writes it); null for none.
 * As pap_tree::Site::from_url: `https`, or `http` and `https` on localhost;
 * never an IPv6 address. */
function siteOf(url: string | undefined): string | null {
  if (typeof url !== "string") return null;
  let u: URL;
  try {
    u = new URL(url);
  } catch {
    return null;
  }
  if (u.protocol !== "https:" && u.protocol !== "http:") return null;
  const host = u.hostname;
  if (!host || host.startsWith("[")) return null;
  const local = host === "localhost" || host.endsWith(".localhost") || host === "127.0.0.1";
  if (u.protocol === "http:" && !local) return null;
  return u.origin;
}

/** The site of the document a port came from, as Firefox says: its address
 * and its origin, which must agree. */
function senderSite(s: MessageSender): string | null {
  const byUrl = siteOf(s.url);
  const byOrigin = typeof s.origin === "string" ? siteOf(s.origin) : byUrl;
  return byUrl !== null && byUrl === byOrigin ? byUrl : null;
}

function toHelper(msg: unknown) {
  if (!helper) return;
  try {
    helper.postMessage(msg);
  } catch {
    // The port went: its onDisconnect stops everything.
  }
}

function post(doc: Doc, msg: unknown) {
  try {
    doc.port.postMessage(msg);
  } catch {
    drop(doc, false);
  }
}

/** Forgets `doc`, tells the helper it has gone, and with `stopPage` closes
 * its port, which stops its page's script. */
function drop(doc: Doc | undefined, stopPage: boolean) {
  if (!doc || docs.get(doc.id) !== doc) return;
  docs.delete(doc.id);
  if (byTab.get(doc.tabId) === doc) byTab.delete(doc.tabId);
  if (doc.told) toHelper({ type: "gone", doc: doc.id });
  if (stopPage) {
    try {
      doc.port.postMessage({ type: "stop" });
    } catch {
      // Closed already.
    }
    try {
      doc.port.disconnect();
    } catch {
      // Closed already.
    }
  }
}

function dropAll() {
  injecting.clear();
  for (const d of [...docs.values()]) drop(d, true);
}

/** The helper reads these sites now: a document of any other stops, and the
 * front tabs of these sites are read. */
function observe(sites: unknown[]) {
  allowed = new Set(sites.map((s) => (typeof s === "string" ? siteOf(s) : null)).filter((s): s is string => s !== null));
  if (allowed.size === 0) {
    dropAll();
    return;
  }
  for (const d of [...docs.values()]) if (!allowed.has(d.origin)) drop(d, true);
  void scan();
}

async function scan() {
  let tabs: Tab[];
  try {
    tabs = await browser.tabs.query({ active: true, windowType: "normal" });
  } catch {
    return;
  }
  for (const t of tabs) void consider(t);
}

/** Whether window `id` is minimized (or gone): its front tab is not shown,
 * so it is never read. */
async function minimized(id: number): Promise<boolean> {
  try {
    return (await browser.windows.get(id)).state === "minimized";
  } catch {
    return true;
  }
}

/** Runs in the page's add-on world before page.js: the site page.js is put in
 * for. page.js runs only in a document of that site (a tab may have moved on
 * to another page between the two). Self-contained: Firefox sends its text. */
function expectSite(site: string) {
  (globalThis as unknown as { plutosPapFor?: string }).plutosPapFor = site;
}

/** Puts page.js into `tab` if it is the front tab of a window that isn't
 * minimized, loaded, not private, of a site the helper reads, and not read
 * already. */
/** What reading a page sends beyond its content: the person's activity on
 * it and its address. The manifest declares it optional (ADR-0043: the route
 * is off by default), so it is sent only once the person allowed it. */
const PAGE_DATA = { data_collection: ["websiteActivity", "browsingActivity"] };

/** A read was wanted, and the person hadn't allowed PAGE_DATA. */
let wantsConsent = false;

async function consented(): Promise<boolean> {
  try {
    return await browser.permissions.contains(PAGE_DATA);
  } catch {
    return false;
  }
}

async function consider(tab: Tab) {
  const id = tab.id;
  if (allowed.size === 0 || id === undefined || !tab.active || tab.incognito || tab.status !== "complete") return;
  const site = siteOf(tab.url);
  if (site === null || !allowed.has(site) || byTab.has(id)) return;
  const until = injecting.get(id);
  if (until !== undefined && until > Date.now()) return;
  injecting.set(id, Date.now() + INJECT_WAIT_MS);
  try {
    // The person hasn't let the add-on send what reading a page sends
    // (the optional data in the manifest): nothing is put in, and the popup
    // offers to ask them.
    if (!(await consented())) {
      wantsConsent = true;
      injecting.delete(id);
      return;
    }
    if (await minimized(tab.windowId)) {
      injecting.delete(id);
      return;
    }
    // Firefox ESR has no `documentIds`: the target is the tab's top frame,
    // whatever document it holds when each script lands. page.js checks the
    // site itself (expectSite), so one that lands elsewhere does nothing.
    const target = { tabId: id, frameIds: [0] };
    await browser.scripting.executeScript({ target, func: expectSite, args: [site] });
    await browser.scripting.executeScript({ target, files: [PAGE_SCRIPT] });
  } catch {
    injecting.delete(id);
  }
}

/** A window was minimized or shown again: a minimized window's document
 * stops, and the front tabs of the others are read. */
async function windowsChanged() {
  for (const d of [...docs.values()]) if (await minimized(d.windowId)) drop(d, true);
  if (allowed.size > 0) void scan();
}

/** A page's script opened its port: taken only when Firefox says it is the
 * top document of a front, non-private tab that page.js was just put into,
 * of a site the helper reads, and that tab has no document read yet. */
function connected(port: Port) {
  const s = port.sender;
  const tab = s?.tab;
  const tabId = tab?.id;
  const site = s ? senderSite(s) : null;
  const until = tabId === undefined ? undefined : injecting.get(tabId);
  const ok =
    port.name === "pap" &&
    s !== undefined &&
    s.id === browser.runtime.id &&
    tab !== undefined &&
    tabId !== undefined &&
    s.frameId === 0 &&
    !tab.incognito &&
    tab.active &&
    site !== null &&
    siteOf(tab.url) === site &&
    allowed.has(site) &&
    until !== undefined &&
    until > Date.now() &&
    !byTab.has(tabId);
  if (!ok || tab === undefined || tabId === undefined || site === null) {
    // A tab whose injection came to nothing may be tried again at once.
    if (tabId !== undefined && !byTab.has(tabId)) injecting.delete(tabId);
    port.disconnect();
    return;
  }
  injecting.delete(tabId);
  const doc: Doc = {
    id: nextDoc++,
    tabId,
    origin: site,
    port,
    windowId: tab.windowId,
    dpr: null,
    told: false,
    observed: false,
    last: "",
    queue: Promise.resolve(),
  };
  docs.set(doc.id, doc);
  byTab.set(tabId, doc);
  port.onMessage.addListener((m) => fromPage(doc, m));
  port.onDisconnect.addListener(() => drop(doc, false));
}

/** What a page's script sends: its scale, its frames and its results, and
 * nothing else. Any other field (an address, a site, a document) is never
 * read. */
function fromPage(doc: Doc, raw: unknown) {
  if (docs.get(doc.id) !== doc || !raw || typeof raw !== "object") return;
  const m = raw as { type?: unknown; dpr?: unknown; frame?: unknown; result?: unknown };
  switch (m.type) {
    case "scale":
      if (typeof m.dpr === "number" && Number.isFinite(m.dpr) && m.dpr > 0 && m.dpr <= 64) {
        doc.dpr = m.dpr;
        tell(doc);
      }
      break;
    case "frame":
      if (doc.observed) toHelper({ type: "frame", doc: doc.id, frame: m.frame });
      break;
    case "result":
      if (doc.told) toHelper({ type: "result", doc: doc.id, result: m.result });
      break;
  }
}

/** Tells the helper where `doc` is now, as Firefox has it, if anything
 * changed; the first time, the page's script starts reading after it. */
function tell(doc: Doc) {
  doc.queue = doc.queue.then(() => tellNow(doc)).catch(() => drop(doc, true));
}

async function tellNow(doc: Doc) {
  const tab = await browser.tabs.get(doc.tabId);
  const zoom = await browser.tabs.getZoom(doc.tabId);
  const hidden = await minimized(tab.windowId);
  if (docs.get(doc.id) !== doc || doc.dpr === null) return;
  const url = tab.url ?? "";
  if (
    !tab.active ||
    hidden ||
    tab.incognito ||
    siteOf(url) !== doc.origin ||
    !allowed.has(doc.origin) ||
    new TextEncoder().encode(url).length > MAX_URL_BYTES ||
    !(Number.isFinite(zoom) && zoom > 0)
  ) {
    drop(doc, true);
    return;
  }
  doc.windowId = tab.windowId;
  const msg = { type: "doc", doc: doc.id, window: tab.windowId, url, front: tab.active, zoom, scale: doc.dpr / zoom };
  const text = JSON.stringify(msg);
  if (text !== doc.last) {
    doc.last = text;
    doc.told = true;
    toHelper(msg);
  }
  if (!doc.observed) {
    doc.observed = true;
    post(doc, { type: "observe" });
  }
}

/** What the helper sends (the host lets through only its four kinds). */
function fromHelper(raw: unknown) {
  retryMs = 0;
  if (!raw || typeof raw !== "object") return;
  const m = raw as { type?: unknown; sites?: unknown; doc?: unknown; invoke?: unknown; expect?: unknown };
  const doc = typeof m.doc === "number" ? docs.get(m.doc) : undefined;
  switch (m.type) {
    case "observe":
      observe(Array.isArray(m.sites) ? m.sites : []);
      break;
    case "stop":
      observe([]);
      break;
    case "snapshot":
      if (doc?.observed) post(doc, { type: "snapshot" });
      break;
    case "invoke":
      if (doc?.observed) post(doc, { type: "invoke", invoke: m.invoke, expect: m.expect });
      // A document that has gone: the helper hears so again.
      else if (typeof m.doc === "number") toHelper({ type: "gone", doc: m.doc });
      break;
  }
}

function connectHelper() {
  if (helper) return;
  let port: Port;
  try {
    port = browser.runtime.connectNative(HOST);
  } catch {
    later();
    return;
  }
  helper = port;
  port.onMessage.addListener(fromHelper);
  port.onDisconnect.addListener(() => {
    if (helper !== port) return;
    helper = null;
    allowed = new Set();
    dropAll();
    later();
  });
  port.postMessage({ type: "pap" });
}

/** Opens the native port again after a wait that doubles. Firefox may put
 * this background to sleep meanwhile (it has no port to keep it awake), and
 * a sleeping background's timers are lost: an alarm, which wakes it, opens
 * it within a minute or two anyway, and so does any tab event (the script
 * starts again from the top). */
function later() {
  retryMs = Math.min(retryMs ? retryMs * 2 : RETRY_FIRST_MS, RETRY_MOST_MS);
  setTimeout(connectHelper, retryMs);
  browser.alarms.create(RETRY_ALARM, { delayInMinutes: 1 });
}

browser.runtime.onConnect.addListener(connected);

// The person allowed the page data (from the popup, or the add-on's page in
// Firefox's settings): the front tabs of the sites read are read now. Taken
// back: every page stops.
browser.permissions.onAdded.addListener(() => {
  if (allowed.size > 0) void scan();
});
browser.permissions.onRemoved.addListener(() => {
  void consented().then((ok) => {
    if (!ok) dropAll();
  });
});

// The popup asks whether to offer the question. Only the add-on's own pages
// may ask, never a script in a web page.
browser.runtime.onMessage.addListener((msg, sender) => {
  if (sender.id !== browser.runtime.id || !String(sender.url ?? "").startsWith(browser.runtime.getURL(""))) {
    return undefined;
  }
  if (!msg || typeof msg !== "object" || (msg as { type?: unknown }).type !== "pap-consent") return undefined;
  return consented().then((ok) => ({ wanted: wantsConsent && !ok }));
});

browser.tabs.onActivated.addListener(({ tabId, previousTabId, windowId }) => {
  if (previousTabId !== undefined) drop(byTab.get(previousTabId), true);
  for (const d of [...docs.values()]) if (d.windowId === windowId && d.tabId !== tabId) drop(d, true);
  browser.tabs.get(tabId).then(consider, () => {});
});

browser.tabs.onUpdated.addListener((tabId, change, tab) => {
  const d = byTab.get(tabId);
  if (d) {
    // Another page is loading, or the address is now another site's.
    if (change.status === "loading" || (change.url !== undefined && siteOf(change.url) !== d.origin)) drop(d, true);
    else if (change.url !== undefined) tell(d);
  }
  if (change.status === "complete" || change.url !== undefined) void consider(tab);
});

browser.tabs.onRemoved.addListener((tabId) => {
  injecting.delete(tabId);
  drop(byTab.get(tabId), false);
});

browser.tabs.onDetached.addListener((tabId) => drop(byTab.get(tabId), true));

browser.windows.onFocusChanged.addListener(() => {
  void windowsChanged();
});

browser.tabs.onAttached.addListener((tabId) => {
  browser.tabs.get(tabId).then(consider, () => {});
});

// The zoom changed: the page says its device pixel ratio again, and the
// helper hears both.
browser.tabs.onZoomChange.addListener(({ tabId }) => {
  const d = byTab.get(tabId);
  if (d?.observed) post(d, { type: "measure" });
});

// Firefox starts this background when it starts, and when the add-on is
// installed: the native port opens then.
browser.runtime.onStartup.addListener(() => {});
browser.runtime.onInstalled.addListener(() => {});
browser.alarms.onAlarm.addListener((alarm) => {
  if (alarm.name === RETRY_ALARM) connectHelper();
});
connectHelper();
