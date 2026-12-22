// The App store, a white window (board: PvAppStore; startApp's look
// "light"). Tabs: Discover, Installed, Made for you, Websites.
//
// The page holds no secrets and starts nothing itself. Installing and
// removing are typed calls; agentd's question is shown on the shell's dock,
// never in this window, and the host sends a `settled` event when it ends.
// The Install button disables on the first click (one install call per click
// sequence: `pendingRef` is set before the call goes out). Everything the host
// says, including listings from the stores, is shown as text, never markup.
import { useEffect, useRef, useState } from "preact/hooks";
import type { AppCall } from "../../gen/apps/AppCall";
import { appCall, onHostEvent } from "../../lib/appbridge";
import { Segmented } from "../../lib/components/Segmented";
import { type AppApi, startApp } from "../_shell";
import { Browse } from "./Browse";
import { Detail } from "./Detail";
import { Installed, MadeApps } from "./Installed";
import "./store.css";
import {
  type EntryView,
  type InstalledApp,
  type InstalledReply,
  type MadeAppView,
  type Pending,
  type Reach,
  type RowView,
  type SearchReply,
  type Settled,
  type Source,
  sourceKey,
  type Tab,
  type WebAppView,
} from "./types";
import { WebApps } from "./WebApp";

const TABS: { value: Tab; label: string }[] = [
  { value: "discover", label: "Discover" },
  { value: "installed", label: "Installed" },
  { value: "made", label: "Made for you" },
  { value: "websites", label: "Websites" },
];

const words = (e: unknown): string => (e instanceof Error ? e.message : String(e));

function report(what: string, e: unknown): void {
  console.log(`store: ${what} failed: ${words(e)}`);
}

interface Open {
  entry: EntryView;
  row: RowView | null;
}

const isSource = (s: unknown): s is Source => s === "apt" || s === "snap" || s === "flatpak";

/** The saved state of the page: the tab and the last search. */
function restore(text: string | null): { tab: Tab; query: string } {
  try {
    const s = JSON.parse(text ?? "null") as { tab?: unknown; query?: unknown } | null;
    const tab = TABS.find((t) => t.value === s?.tab)?.value ?? "discover";
    const query = typeof s?.query === "string" ? s.query.slice(0, 100) : "";
    return { tab, query };
  } catch {
    return { tab: "discover", query: "" };
  }
}

function Store({ app }: { app: AppApi }) {
  const saved = restore(app.restored);
  const [tab, setTab] = useState<Tab>(saved.tab);
  const [query, setQuery] = useState(saved.query);
  const [rows, setRows] = useState<RowView[] | null>(null);
  const [reach, setReach] = useState<Reach | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [searching, setSearching] = useState(false);
  const [starting, setStarting] = useState(true);
  const [open, setOpen] = useState<Open | null>(null);
  const [installed, setInstalled] = useState<InstalledReply | null>(null);
  const [made, setMade] = useState<MadeAppView[] | null>(null);
  const [notice, setNotice] = useState<{ text: string; bad: boolean } | null>(null);
  const [pending, setPending] = useState<Pending | null>(null);
  // Set before the call goes out, so a second click can't send a second call.
  const pendingRef = useRef<string | null>(null);
  const searchSeq = useRef(0);

  const launch = (app.launch ?? null) as { detail?: { source?: unknown; id?: unknown } | null } | null;

  const loadInstalled = () =>
    appCall({ call: "store_installed" }).then(
      (r) => setInstalled(r as InstalledReply),
      (e: unknown) => report("store_installed", e),
    );
  const loadMade = () =>
    appCall({ call: "store_made_apps" }).then(
      (r) => setMade((r as { apps: MadeAppView[] }).apps),
      (e: unknown) => report("store_made_apps", e),
    );

  // First open: get the list ready ("Getting the app list…"), then read what
  // is installed. `store --detail` opens straight on that app.
  useEffect(() => {
    let live = true;
    appCall({ call: "store_refresh" })
      .then(
        (r) => {
          if (live) setReach(r as Reach);
        },
        (e: unknown) => report("store_refresh", e),
      )
      .finally(() => {
        if (live) setStarting(false);
      });
    void loadInstalled();
    void loadMade();
    const d = launch?.detail;
    if (d && isSource(d.source) && typeof d.id === "string") {
      const entry: EntryView = {
        source: d.source,
        source_label: { apt: "Ubuntu", snap: "Snap Store", flatpak: "Flathub" }[d.source],
        id: d.id,
        name: d.id,
        summary: "",
        icon: "pikko://app/store/generic.svg",
        verified: false,
        size_text: "",
      };
      setOpen({ entry, row: null });
    }
    return () => {
      live = false;
    };
  }, []);

  // How an approval ended.
  useEffect(
    () =>
      onHostEvent((event) => {
        const e = event as { event?: string; data?: Settled } | null;
        if (e?.event !== "settled" || !e.data) return;
        const d = e.data;
        pendingRef.current = null;
        setPending(null);
        setNotice({ text: d.message, bad: d.how === "failed" });
        if (d.installed) setInstalled(d.installed);
        if (d.made) setMade(d.made.apps);
      }),
    [],
  );

  useEffect(() => {
    app.saveState(JSON.stringify({ tab, query }));
  }, [tab, query]);

  const search = (q: string) => {
    const seq = ++searchSeq.current;
    setSearching(true);
    setNotice(null);
    appCall({ call: "store_search", args: { query: q } }).then(
      (r) => {
        if (seq !== searchSeq.current) return;
        const s = r as SearchReply;
        setRows(s.rows);
        setReach(s);
        setMessage(s.message ?? null);
        setSearching(false);
      },
      (e: unknown) => {
        if (seq !== searchSeq.current) return;
        setNotice({ text: words(e), bad: true });
        setSearching(false);
      },
    );
  };

  const ask = async (key: string, call: AppCall): Promise<void> => {
    if (pendingRef.current !== null) return;
    pendingRef.current = key;
    setPending({ key, waiting: false });
    setNotice(null);
    try {
      const r = (await appCall(call)) as { state: string; message: string };
      if (r.state === "waiting") {
        if (pendingRef.current === key) setPending({ key, waiting: true });
      } else {
        pendingRef.current = null;
        setPending(null);
        setNotice({ text: r.message, bad: false });
        void loadInstalled();
        void loadMade();
      }
    } catch (e) {
      pendingRef.current = null;
      setPending(null);
      setNotice({ text: words(e), bad: true });
    }
  };

  const onOpen = (entry: EntryView, row: RowView | null) => {
    if (entry.source === "made") {
      setTab("made");
    } else if (entry.source === "web") {
      setTab("websites");
    } else {
      setNotice(null);
      setOpen({ entry, row });
    }
  };

  const onOpenInstalled = (a: InstalledApp) => {
    setTab("discover");
    onOpen(
      { source: a.source, source_label: a.source_label, id: a.id, name: a.name, summary: "", icon: a.icon, verified: false, size_text: "" },
      null,
    );
  };

  const installedKeys = new Set((installed?.apps ?? []).map((a) => sourceKey(a.source, a.id)));
  const web: WebAppView[] | null = installed === null ? null : installed.web_apps;

  return (
    <main class="store">
      <header class="top">
        <h1>App store</h1>
        <Segmented<Tab>
          label="Sections"
          options={TABS}
          value={tab}
          onChange={(t) => {
            setTab(t);
            setOpen(null);
            setNotice(null);
          }}
        />
      </header>

      {starting ? (
        <p class="hint" role="status">
          Getting the app list…
        </p>
      ) : null}
      {notice !== null ? (
        <p class={notice.bad ? "notice error" : "notice"} role={notice.bad ? "alert" : "status"} data-part="notice">
          {notice.text}
        </p>
      ) : null}

      <div class="body">
        {tab === "discover" ? (
          open !== null ? (
            <Detail
              entry={open.entry}
              row={open.row}
              icon={open.entry.icon}
              pending={pending}
              installed={installedKeys}
              onBack={() => setOpen(null)}
              onSource={(entry) => setOpen({ entry, row: open.row })}
              ask={ask}
            />
          ) : (
            <Browse
              query={query}
              setQuery={setQuery}
              rows={rows}
              reach={reach}
              message={message}
              searching={searching}
              onSearch={search}
              onOpen={onOpen}
            />
          )
        ) : tab === "installed" ? (
          <Installed
            apps={installed === null ? null : installed.apps}
            failed={installed?.failed ?? []}
            pending={pending}
            ask={ask}
            onOpen={onOpenInstalled}
          />
        ) : tab === "made" ? (
          <MadeApps apps={made} pending={pending} ask={ask} />
        ) : (
          <WebApps
            apps={web}
            ready={installed?.ready_apps ?? []}
            onChange={(lists) => setInstalled((i) => ({ apps: [], failed: [], ...i, ...lists }))}
          />
        )}
      </div>
    </main>
  );
}

startApp((app) => <Store app={app} />, { look: "light" });
