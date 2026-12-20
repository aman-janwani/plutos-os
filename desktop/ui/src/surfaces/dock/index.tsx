// The dock, on the main screen: the ask bar (with suggestion chips while it
// is empty), the microphone, pinned apps, running apps and All apps (which
// slides the apps in from the side: the Apps grid's side panel), and above it the
// assistant's card: Working, Done (with Undo), Needs your OK (agentd's exact
// lists, its approve label and Not now), Refused, an error (Try again), or
// the assistant being off (Start it) or in safe mode (Check my settings).
//
// The host sends the dock's state (`dock`, `indicator`, `glass`) once this
// page is ready. The answer to the user's ask comes as `agent_card`; the
// answer to an approve or an undo comes back as that call's reply, in the
// place of the card clicked; agentd's own cards (pushed approvals, safe
// mode) come as `agent_card_pushed`, and approvals asked for in the command
// bar's AI chat as `agent_card_queued`; both wait in a queue behind the
// user's answer. No card is ever dropped or replaced unseen. Every name, title and word from agentd
// is outside text: text nodes only.
//
// Asks-first stays asks-first: one approve per click (a double-click or a
// second Enter sends nothing more; the host checks again), no "always
// allow", and Esc on an approval card is Not now. A card's buttons take a
// click only once the card has been up a moment (they look unavailable
// until then) and only when the press started on that same card, so a
// click meant for the card before never lands on the one that replaced it.
//
// The surface is as tall as the dock at the bottom of the screen. While
// a card, the chips or a notice is shown it asks the host for room above
// the dock and takes clicks only on the dock and on what is shown.
//
// Auto-hide (`dock_autohide`, and `?autohide=1` in the page's address so it
// starts out of sight; on by default, Settings > Appearance): the host then
// reserves no room and the dock sits out of sight below the screen's edge,
// the surface taking pointer events only on a HOT_STRIP-tall strip along the
// whole bottom edge (the whole width, so the edge works wherever the pointer
// meets it, as on a Mac). The pointer resting there for REVEAL_MS brings the
// dock up (a pass to the bottom of a window doesn't); once it leaves the dock
// and what it shows, it goes after HIDE_MS (coming back cancels that). While
// shown, clicks land on the dock (down to the screen's edge, so the way from
// the strip to the dock is not a gap), what is shown above it and the strip.
// The dock never hides while it holds the keyboard (a Super tap, Super+D, the
// ask bar), a card, the chips, a notice or the tour's chip is up (an
// approval is a card: it is never hidden or dismissed by this), the mic is
// on, or a press or drag is in progress. Hidden, it is `inert` and
// `aria-hidden` (no focus, no screen reader), and Super reveals it. It moves
// by `translate` and opacity only, over --dur-base in and --dur-fast out.
//
// A Super tap (or the menu bar's "Ask to change") has the host give the
// dock the keyboard outright (`ask_bar_focus`). Until it is given back
// (`surface_release_keyboard`: Esc, a click anywhere outside the dock and
// its card, opening an app; or the host takes it back itself:
// `keyboard_released`), the surface covers the screen with a clear layer
// that takes that click: windows can't take the keyboard while the dock
// holds it, and the host can't see clicks on them. Super+D
// (`keyboard_focus`) holds the keyboard the same way, on the first app.
import { render, type ComponentChildren, type RefObject } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import "../../lib/base.css";
import "./dock.css";
import { call, on, startShellProvider } from "../../lib/bridge";
import type { AgentCard } from "../../gen/AgentCard";
import type { DockApp } from "../../gen/DockApp";
import type { Rect } from "../../gen/Rect";
import type { Where } from "../../gen/Where";
import { Button } from "../../lib/components/Button";
import { AppIcon, appIconKey } from "../../lib/components/AppIcon";
import { Card } from "../../lib/components/Card";
import { LogoMark } from "../../lib/components/Logo";
import { Chip } from "../../lib/components/Chip";
import { cannedText } from "./canned";

/** What the dock reserves (pikko_shell_core::dock::DOCK_HEIGHT). */
const DOCK_HEIGHT = 96;
/** The strip along the bottom edge that takes the pointer while the dock is
 * hidden (pikko_shell_core::dock::DOCK_HOT_STRIP). */
const HOT_STRIP = 3;
/** The pointer rests this long on the strip before the dock comes up.
 * motion-exception: hover intent (a timer for the pointer, not an animation). */
const REVEAL_MS = 150;
/** The pointer has been off the dock this long before it goes.
 * motion-exception: hover intent (a timer for the pointer, not an animation). */
const HIDE_MS = 500;
/** The most room asked for while holding the keyboard (the host limits
 * it to the screen, below the menu bar). */
const ALL_THE_ROOM = 4096;
/** Room for the shadow above what is shown. */
const GUTTER = 16;
const NOTICE_MS = 4000;
/** How long a new card is up before its buttons take a click. */
const ARM_MS = 600;
/** How long "Starting…" waits for the assistant. */
const START_MS = 15000;
const DEFAULT_PLACEHOLDER = "Ask your computer anything";
const CHIPS = ["Make the text bigger", "Free up space", "Pause the music"];
const ALREADY_ANSWERED = "You already answered this.";
const ALREADY_UNDONE = "That's already being put back.";
const NOT_STARTED = "Plutos's assistant didn't start. Try again in a moment.";
/** What a card agentd raised by itself says, in the shell's own words. */
const PUSHED_ASKER = "Plutos is asking on its own";
/** What a card asked for in the command bar's AI chat says. */
const CHAT_ASKER = "You asked in AI chat";

type Busy = "approve" | "undo" | "start" | null;
/** Where a card came from: the user's ask, an approve's or undo's answer,
 * agentd by itself, or an ask in AI chat. Only an ask's error offers Try
 * again. */
type Origin = "ask" | "answer" | "push" | "chat";
/** `asker`: the shell's words for who raised it when the user didn't ask
 * here (kept by the card that answers it). */
type Shown = { card: AgentCard; key: number; origin: Origin; asker: string | undefined };

/** `s` without the picture of approval `id`, if it is that approval. */
function unpictured(s: Shown, id: string): Shown {
  if (s.card.kind !== "needs_approval" || s.card.id !== id || s.card.picture === undefined) return s;
  const { picture: _gone, ...card } = s.card;
  return { ...s, card };
}

function message(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

/** A reply's `ok` as a card, if it is one. */
function asCard(v: unknown): AgentCard | null {
  return v !== null && typeof v === "object" && typeof (v as { kind?: unknown }).kind === "string"
    ? (v as AgentCard)
    : null;
}

/** This screen's dock glass slice, at the host's latest `glass` version. */
function glassUrl(version: number): string | null {
  const output = new URLSearchParams(location.search).get("output");
  if (!output || !/^[A-Za-z0-9_-]{1,64}$/.test(output)) return null;
  const url = `../glass/${output}/dock.png`;
  return version > 0 ? `${url}?v=${version}` : url;
}

/** Whether the dock hides itself when the page opens (`?autohide=1`). */
function autohideFromQuery(): boolean {
  return new URLSearchParams(location.search).get("autohide") === "1";
}

/** The dock's box where it rests, without the vertical slide it has while
 * it comes and goes (clicks and the glass follow where it will be). */
function restingRect(el: HTMLElement): DOMRect {
  const r = el.getBoundingClientRect();
  const slide = new DOMMatrix(getComputedStyle(el).transform).m42;
  return new DOMRect(r.left, r.top - slide, r.width, r.height);
}

function toRect(r: DOMRect): Rect {
  return {
    x: Math.floor(r.left),
    y: Math.floor(r.top),
    width: Math.max(0, Math.ceil(r.width)),
    height: Math.max(0, Math.ceil(r.height)),
  };
}

const isStartCard = (c: AgentCard) => c.kind === "assistant_off" && c.safe_mode === null;

function Dock() {
  const [pinned, setPinned] = useState<DockApp[]>([]);
  const [running, setRunning] = useState<DockApp[]>([]);
  /** The answer to the user's ask (or to a card they answered), in front. */
  const [own, setOwn] = useState<Shown | null>(null);
  /** agentd's own cards, waiting behind it, oldest first. */
  const [queue, setQueue] = useState<Shown[]>([]);
  const [busy, setBusy] = useState<{ key: number; what: Busy } | null>(null);
  const [note, setNote] = useState<{ key: number; text: string } | null>(null);
  const [armed, setArmed] = useState<number | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [placeholder, setPlaceholder] = useState(DEFAULT_PLACEHOLDER);
  const [text, setText] = useState("");
  const [askFocused, setAskFocused] = useState(false);
  const [glassVersion, setGlassVersion] = useState(0);
  /** The tour's chip (first-run, R18), while the tour is on. */
  const [tour, setTour] = useState<string | null>(null);
  const tourRef = useRef<string | null>(null);
  /** The host gave the dock the keyboard; it must be given back. */
  const [engaged, setEngaged] = useState(false);
  /** The dock hides itself (Settings; the host's `dock_autohide`). */
  const [autohide, setAutohide] = useState(autohideFromQuery);
  /** The pointer has rested on the bottom edge, or is on the dock. */
  const [hover, setHover] = useState(false);
  /** The dock is up, or was until its hide delay runs out. */
  const [open, setOpen] = useState(() => !autohideFromQuery());
  /** A button or key of the pointer is down (a press or a drag). */
  const [pressed, setPressed] = useState(false);

  const inputRef = useRef<HTMLInputElement>(null);
  const dockRef = useRef<HTMLElement>(null);
  const overlayRef = useRef<HTMLDivElement>(null);
  const glassRef = useRef<HTMLDivElement>(null);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const cardsRef = useRef<HTMLDivElement>(null);
  const lastAsk = useRef<string | null>(null);
  /** Approval ids answered and change ids undone from this page. */
  const sent = useRef(new Set<string>());
  const keyRef = useRef(0);
  const engagedRef = useRef(false);
  engagedRef.current = engaged;
  const autohideRef = useRef(autohide);
  autohideRef.current = autohide;
  const hoverRef = useRef(false);
  /** Where the pointer last was, and whether that is still on the dock (its
   * card may have gone from under a pointer that hasn't moved). */
  const pointerAt = useRef<{ x: number; y: number } | null>(null);
  const recheckHover = useRef<() => void>(() => undefined);
  /** Whether the dock is drawn now: always, unless it hides itself. */
  const visibleRef = useRef(true);
  /** Where the keyboard goes once the dock is shown (a Super tap or Super+D
   * while it was out of sight; it can't take focus before that). */
  const pendingFocus = useRef<"ask" | "app" | null>(null);
  const ownRef = useRef<Shown | null>(null);
  /** Whether the last indicator said agentd is up (see the `indicator` event). */
  const agentUpRef = useRef(false);
  ownRef.current = own;
  const queueRef = useRef<Shown[]>([]);
  queueRef.current = queue;
  const shown = own ?? queue[0] ?? null;
  const shownRef = useRef<Shown | null>(null);
  shownRef.current = shown;
  /** As of now, before the next render (a double-click's second click
   * comes before it): what is busy, which card is armed, and which card
   * the last press started on. */
  const busyRef = useRef<{ key: number; what: Busy } | null>(null);
  const armedRef = useRef<number | null>(null);
  const downRef = useRef<number | null>(null);
  /** The next focus of the ask bar is the keyboard coming back (after a
   * card), not the user going there: no chips for it. */
  const quietFocus = useRef(false);

  const setBusyNow = (b: { key: number; what: Busy } | null) => {
    busyRef.current = b;
    setBusy(b);
  };

  const focusAsk = (chips: boolean) => {
    quietFocus.current = !chips;
    inputRef.current?.focus();
    quietFocus.current = false;
  };

  /** The tour is over (a reply came, or the chip was dismissed): the chip
   * goes and the host is told once. */
  const endTour = () => {
    if (tourRef.current === null) return;
    tourRef.current = null;
    setTour(null);
    call({ call: "first_run_tour_done" }).catch(() => undefined);
  };

  const askerOf = (origin: Origin) =>
    origin === "push" ? PUSHED_ASKER : origin === "chat" ? CHAT_ASKER : undefined;
  const make = (card: AgentCard, origin: Origin, asker = askerOf(origin)): Shown => ({
    card,
    key: ++keyRef.current,
    origin,
    asker,
  });

  /** The card with `key` becomes `card` (an approve's or undo's answer); if
   * that card is gone, the answer still shows (in front, or queued). */
  const replace = (key: number, card: AgentCard) => {
    const was = ownRef.current?.key === key ? ownRef.current : queueRef.current.find((s) => s.key === key);
    const next = make(card, "answer", was?.asker);
    if (ownRef.current?.key === key) {
      setOwn(next);
    } else if (queueRef.current.some((s) => s.key === key)) {
      setQueue((q) => q.map((s) => (s.key === key ? next : s)));
    } else if (!ownRef.current) {
      setOwn(next);
    } else {
      setQueue((q) => [...q, next]);
    }
  };

  /** The card with `key` goes (closed, answered Not now). */
  const remove = (key: number) => {
    if (ownRef.current?.key === key) setOwn(null);
    setQueue((q) => q.filter((s) => s.key !== key));
  };

  useEffect(() => {
    const offs = [
      on("dock", (d) => {
        setPinned(d.pinned);
        setRunning(d.running);
      }),
      on("agent_card", (c) => {
        setOwn(make(c, "ask"));
        endTour();
      }),
      // The host's chip (or its removal): never echoed back as tour_done.
      on("tour_hint", (d) => {
        tourRef.current = d.chip;
        setTour(d.chip);
      }),
      on("agent_card_pushed", (c) => setQueue((q) => [...q, make(c, "push")])),
      on("agent_card_queued", (c) => setQueue((q) => [...q, make(c, "chat")])),
      // A question closed elsewhere (answered, expired, its session ended):
      // the picture of what it would press goes at once (Task 36).
      on("agent_card_closed", ({ id }) => {
        setOwn((o) => (o ? unpictured(o, id) : o));
        setQueue((q) => q.map((s) => unpictured(s, id)));
      }),
      on("indicator", (d) => {
        // agentd is back: the "isn't running" cards go by themselves. Only a
        // change from off to up is "back": an ask that dies with agentd ends
        // before the event stream says Down, so the indicator can step from
        // Thinking to up just after the card showed, and that is not agentd
        // returning.
        const wasUp = agentUpRef.current;
        agentUpRef.current = d.state.kind !== "off";
        if (!agentUpRef.current || wasUp) return;
        if (ownRef.current && isStartCard(ownRef.current.card)) setOwn(null);
        setQueue((q) => q.filter((s) => !isStartCard(s.card)));
      }),
      on("glass", (d) => setGlassVersion(d.version)),
      on("dock_autohide", (d) => setAutohide(d.on)),
      on("ask_bar_focus", (d) => {
        setPlaceholder(d.placeholder || DEFAULT_PLACEHOLDER);
        engagedRef.current = true;
        setEngaged(true);
        pendingFocus.current = "ask";
        takePendingFocus();
      }),
      // Super+D: the keyboard on the dock's first app (All apps when
      // there are none), held the same way until it is given back.
      on("keyboard_focus", () => {
        engagedRef.current = true;
        setEngaged(true);
        pendingFocus.current = "app";
        takePendingFocus();
      }),
      on("keyboard_released", () => letGo()),
      // Settings' canned ask, relayed by the shell: its fixed words go in
      // the ask bar as if typed, then the same path as a typed ask.
      on("dock_canned_ask", (d) => {
        const words = cannedText(d.kind);
        if (words === null) return;
        askRef.current(words);
      }),
    ];
    call({ call: "surface_ready" }).catch(() => undefined);
    return () => offs.forEach((off) => off());
  }, []);

  // A new card: its buttons wait a moment, and nothing busy or said
  // carries over from the card before.
  useLayoutEffect(() => {
    armedRef.current = null;
    setArmed(null);
    downRef.current = null;
    if (busyRef.current && busyRef.current.key !== shown?.key) setBusyNow(null);
    if (!shown) return;
    const key = shown.key;
    const t = window.setTimeout(() => {
      armedRef.current = key;
      setArmed(key);
    }, ARM_MS);
    return () => window.clearTimeout(t);
  }, [shown?.key]);

  // A new answer takes the keyboard when the user is with the dock and not
  // typing something new, so Tab reaches its buttons next.
  useLayoutEffect(() => {
    if (!shown || shown.card.kind === "working") return;
    const a = document.activeElement;
    const idle =
      !a ||
      a === document.body ||
      cardsRef.current?.contains(a) ||
      (a === inputRef.current && inputRef.current.value === "");
    if (idle) headingRef.current?.focus();
  }, [shown?.key]);

  // Room above the dock and clicks for what is shown; the dock alone after.
  const sentLayout = useRef({ px: 0, rects: "" });
  const sync = () => {
    const dock = dockRef.current;
    if (!dock) return;
    const d = restingRect(dock);
    const strip: Rect = { x: 0, y: window.innerHeight - HOT_STRIP, width: window.innerWidth, height: HOT_STRIP };
    // Hiding itself, the dock takes clicks down to the screen's edge: no gap
    // on the way from the strip to the dock. Otherwise just where it is.
    const own = toRect(d);
    const column: Rect = autohideRef.current
      ? { ...own, height: Math.max(0, Math.ceil(window.innerHeight - own.y)) }
      : own;
    let rects: Rect[] = [column];
    let px = DOCK_HEIGHT;
    const o = overlayRef.current?.getBoundingClientRect();
    if (engagedRef.current) {
      // Every click, so a click outside can give the keyboard back.
      rects = [{ x: 0, y: 0, width: window.innerWidth, height: window.innerHeight }];
      px = ALL_THE_ROOM;
    } else if (autohideRef.current && !visibleRef.current) {
      // Out of sight: only the strip along the bottom edge.
      rects = [strip];
    } else {
      if (autohideRef.current) rects.push(strip);
      if (o && o.height > 0) {
        rects.push(toRect(o));
        px = Math.max(px, Math.ceil(window.innerHeight - o.top) + GUTTER);
      }
    }
    const key = JSON.stringify(rects);
    const last = sentLayout.current;
    const grow = px > last.px;
    const height = () => {
      if (px !== last.px) {
        last.px = px;
        void call({ call: "surface_request_height", args: { px } }).catch(() => undefined);
      }
    };
    const clicks = () => {
      if (key !== last.rects) {
        last.rects = key;
        void call({ call: "surface_set_input_rects", args: { rects } }).catch(() => undefined);
      }
    };
    // Growing: room first, then clicks; shrinking: clicks back first.
    if (grow) {
      height();
      clicks();
    } else {
      clicks();
      height();
    }
    // The glass behind the dock is the bottom strip of this screen's
    // wallpaper: line it up with where the dock is.
    const g = glassRef.current;
    if (g) {
      g.style.backgroundSize = `${window.innerWidth}px ${DOCK_HEIGHT}px`;
      g.style.backgroundPosition = `${-d.left}px ${-(d.top - (window.innerHeight - DOCK_HEIGHT))}px`;
    }
  };
  const syncRef = useRef(sync);
  syncRef.current = sync;
  useLayoutEffect(() => syncRef.current());
  useEffect(() => {
    const again = () => syncRef.current();
    window.addEventListener("resize", again);
    const ro = new ResizeObserver(again);
    if (overlayRef.current) ro.observe(overlayRef.current);
    if (dockRef.current) ro.observe(dockRef.current);
    return () => {
      window.removeEventListener("resize", again);
      ro.disconnect();
    };
  }, []);

  // Esc closes the card (an approval card says Not now) and gives back the
  // keyboard the host gave.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      const handled = shownRef.current !== null || engagedRef.current;
      if (shownRef.current) dismiss();
      if (engagedRef.current) release();
      if (handled) e.preventDefault();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);

  // The pointer: resting on the strip along the bottom edge brings the dock
  // up; being on the dock (and what it shows) keeps it; leaving lets it go.
  // Only the strip takes the pointer while the dock is out of sight, and
  // only the dock, what it shows and the strip while it is up, so these
  // rectangles are where the pointer can be.
  useEffect(() => {
    let reveal: number | undefined;
    const stop = () => {
      window.clearTimeout(reveal);
      reveal = undefined;
    };
    const setOn = (on: boolean) => {
      if (hoverRef.current === on) return;
      hoverRef.current = on;
      setHover(on);
    };
    const reaches = (x: number, y: number) => {
      if (y >= window.innerHeight - HOT_STRIP) return true;
      if (!visibleRef.current) return false;
      const within = (r: DOMRect | undefined, from: number) =>
        r !== undefined && r.width > 0 && x >= r.left && x <= r.right && y >= from;
      const d = dockRef.current ? restingRect(dockRef.current) : undefined;
      if (within(d, d?.top ?? 0)) return true;
      const o = overlayRef.current?.getBoundingClientRect();
      return o !== undefined && o.height > 0 && within(o, o.top);
    };
    recheckHover.current = () => {
      const at = pointerAt.current;
      if (hoverRef.current && at && !reaches(at.x, at.y)) setOn(false);
    };
    const moved = (e: PointerEvent) => {
      pointerAt.current = { x: e.clientX, y: e.clientY };
      if (!reaches(e.clientX, e.clientY)) {
        stop();
        setOn(false);
      } else if (hoverRef.current) {
        // Already counted.
      } else if (visibleRef.current) {
        // Back on a dock that is still up (or going): it stays.
        stop();
        setOn(true);
      } else if (reveal === undefined) {
        reveal = window.setTimeout(() => {
          reveal = undefined;
          setOn(true);
        }, REVEAL_MS);
      }
    };
    const left = () => {
      pointerAt.current = null;
      stop();
      setOn(false);
    };
    const down = () => setPressed(true);
    const up = () => setPressed(false);
    document.addEventListener("pointermove", moved);
    document.addEventListener("pointerdown", down, true);
    document.addEventListener("pointerup", up, true);
    document.addEventListener("pointercancel", up, true);
    document.addEventListener("dragstart", down, true);
    document.addEventListener("dragend", up, true);
    document.addEventListener("drop", up, true);
    document.documentElement.addEventListener("pointerleave", left);
    window.addEventListener("blur", up);
    return () => {
      stop();
      document.removeEventListener("pointermove", moved);
      document.removeEventListener("pointerdown", down, true);
      document.removeEventListener("pointerup", up, true);
      document.removeEventListener("pointercancel", up, true);
      document.removeEventListener("dragstart", down, true);
      document.removeEventListener("dragend", up, true);
      document.removeEventListener("drop", up, true);
      document.documentElement.removeEventListener("pointerleave", left);
      window.removeEventListener("blur", up);
    };
  }, []);

  /** The keyboard goes where a Super tap or Super+D asked, as soon as the
   * dock is drawn (a dock out of sight can't take focus). */
  function takePendingFocus() {
    const want = pendingFocus.current;
    if (!want || !visibleRef.current) return;
    pendingFocus.current = null;
    if (want === "ask") {
      focusAsk(true);
    } else {
      dockRef.current?.querySelector<HTMLButtonElement>('[data-part="app"], .all-apps')?.focus();
    }
  }

  const noticeTimer = useRef<number | undefined>(undefined);
  const say = (words: string) => {
    window.clearTimeout(noticeTimer.current);
    setNotice(words);
    noticeTimer.current = window.setTimeout(() => setNotice(null), NOTICE_MS);
  };

  const ask = (words: string) => {
    const t = words.trim();
    if (!t) return;
    lastAsk.current = t;
    setText("");
    setPlaceholder(DEFAULT_PLACEHOLDER);
    call({ call: "agent_ask", args: { text: t } }).catch((e: unknown) =>
      setOwn(make({ kind: "error", message: message(e) }, "ask")),
    );
  };

  const askRef = useRef(ask);
  askRef.current = ask;

  /** The page stops holding the keyboard (the host has it back). */
  function letGo() {
    if (!engagedRef.current) return;
    engagedRef.current = false;
    setEngaged(false);
    const a = document.activeElement;
    if (a instanceof HTMLElement) a.blur();
  }

  /** Gives the keyboard the host gave back. */
  function release() {
    if (!engagedRef.current) return;
    letGo();
    void call({ call: "surface_release_keyboard" }).catch(() => undefined);
  }

  const decline = (id: string) => {
    if (sent.current.has(id)) return;
    sent.current.add(id);
    void call({ call: "agent_decline", args: { id } }).catch(() => undefined);
  };

  function dismiss() {
    const s = shownRef.current;
    if (!s) return;
    const answering = busyRef.current?.key === s.key && busyRef.current.what === "approve";
    if (s.card.kind === "needs_approval" && !answering) decline(s.card.id);
    remove(s.key);
    focusAsk(false);
  }

  /** A call from card `key`: its answer takes the card's place; a refusal
   * is said on that card in words. */
  const fromCard = (key: number, p: Promise<unknown>, answers: boolean) => {
    p.then(
      (ok) => {
        const card = answers ? asCard(ok) : null;
        if (card) replace(key, card);
      },
      (e: unknown) => {
        if (shownRef.current?.key === key) {
          setNote({ key, text: message(e) });
          setBusyNow(null);
        }
      },
    );
  };

  const isBusy = (key: number) => busyRef.current?.key === key && busyRef.current.what !== null;

  const approve = (key: number, id: string) => {
    if (isBusy(key)) return;
    if (sent.current.has(id)) {
      setNote({ key, text: ALREADY_ANSWERED });
      return;
    }
    sent.current.add(id);
    setBusyNow({ key, what: "approve" });
    fromCard(key, call({ call: "agent_approve", args: { id } }), true);
  };

  // "Always" on a card that offers it (an app's first-use question): one
  // answer per id, as Approve.
  const approveAlways = (key: number, id: string) => {
    if (isBusy(key)) return;
    if (sent.current.has(id)) {
      setNote({ key, text: ALREADY_ANSWERED });
      return;
    }
    sent.current.add(id);
    setBusyNow({ key, what: "approve" });
    fromCard(key, call({ call: "agent_approve_always", args: { id } }), true);
  };

  const notNow = (key: number, id: string) => {
    if (isBusy(key)) return;
    decline(id);
    remove(key);
    focusAsk(false);
  };

  const undo = (key: number, changeId: string) => {
    if (isBusy(key)) return;
    const k = `undo:${changeId}`;
    if (sent.current.has(k)) {
      setNote({ key, text: ALREADY_UNDONE });
      return;
    }
    sent.current.add(k);
    setBusyNow({ key, what: "undo" });
    fromCard(key, call({ call: "agent_undo", args: { change_id: changeId } }), true);
  };

  const startTimer = useRef<number | undefined>(undefined);
  const startAssistant = (key: number) => {
    if (isBusy(key)) return;
    setBusyNow({ key, what: "start" });
    fromCard(key, call({ call: "agent_start_assistant" }), false);
    // Not back in a while: say so, and offer Start it again.
    window.clearTimeout(startTimer.current);
    startTimer.current = window.setTimeout(() => {
      if (busyRef.current?.key === key && busyRef.current.what === "start") {
        setBusyNow(null);
        setNote({ key, text: NOT_STARTED });
      }
    }, START_MS);
  };

  /** All apps: the apps slide in from the side (the Apps grid's side panel,
   * whose own All apps opens the whole grid), and take the keyboard. */
  const openAppsGrid = () => {
    release();
    call({ call: "shell_open", args: { target: "apps_side" } }).catch((e: unknown) => say(message(e)));
  };

  /** Overview: the spaces and "Go back in time" open (and take the keyboard). */
  const openOverview = () => {
    release();
    call({ call: "shell_open", args: { target: "overview" } }).catch((e: unknown) => say(message(e)));
  };

  const openApp = (app: DockApp) => {
    // The app gets the keyboard, not the dock.
    release();
    let p: Promise<unknown>;
    if (app.windows.length === 0) {
      if (!app.desktop_id) return;
      p = call({ call: "apps_launch", args: { desktop_id: app.desktop_id } });
    } else if (app.active_window !== null) {
      p = call({ call: "windows_act", args: { id: app.active_window, action: "minimise" } });
    } else {
      p = call({ call: "windows_act", args: { id: app.windows[0]!, action: "activate" } });
    }
    p.catch((e: unknown) => say(message(e)));
  };

  const close = (key: number) => {
    remove(key);
    focusAsk(false);
  };

  /** A button's action on card `key`: only once the card is armed, and for
   * a pointer click only when the press started on this card. */
  const act = (key: number, fn: () => void) => (e: MouseEvent) => {
    if (armedRef.current !== key) return;
    if (e.detail > 0 && downRef.current !== key) return;
    fn();
  };

  const waiting = queue.length - (own ? 0 : 1);
  const showChips = askFocused && text === "" && !shown;
  const showTour = tour !== null && !shown && !showChips;
  const glass = glassUrl(glassVersion);
  const apps = [...pinned, ...running];

  // Whether the dock is drawn. It never goes while it is being used: it holds
  // the keyboard, a card (an approval too), the chips, a notice or the tour's
  // chip is up, the mic is on (voice isn't built yet: always off), or a
  // press or a drag is going on. Otherwise it follows the pointer, going
  // HIDE_MS after the pointer has left.
  const micOn = false;
  const busyWithIt = engaged || shown !== null || notice !== null || showChips || showTour || askFocused || micOn || pressed;
  const want = !autohide || hover || busyWithIt;
  useEffect(() => {
    if (want) {
      setOpen(true);
      return;
    }
    const t = window.setTimeout(() => setOpen(false), HIDE_MS);
    return () => window.clearTimeout(t);
  }, [want]);
  const visible = want || open;
  visibleRef.current = visible;
  useLayoutEffect(() => {
    takePendingFocus();
    // What is shown may have changed under a pointer that hasn't moved.
    recheckHover.current();
  });
  // Out of sight: nothing in it takes focus or is read out.
  const away = autohide && !visible;

  return (
    <>
      {engaged && (
        <div
          class="catcher"
          data-part="catcher"
          aria-hidden="true"
          onPointerDown={(e) => {
            e.preventDefault();
            release();
          }}
        />
      )}
      <div class="overlay" ref={overlayRef} aria-hidden={away ? "true" : undefined} inert={away}>
        {notice && (
          <p class="notice" role="status">
            {notice}
          </p>
        )}
        {showChips && (
          <div class="chips" role="group" aria-label="Suggestions">
            {CHIPS.map((c) => (
              <Chip
                key={c}
                onPick={() => {
                  setText(c);
                  focusAsk(true);
                }}
              >
                {c}
              </Chip>
            ))}
          </div>
        )}
        {showTour && (
          <div class="tour" role="group" aria-label="Tour" data-part="tour">
            <div class="tour-row">
              <Chip
                onPick={() => {
                  // "Try: make the text bigger" asks "Make the text bigger".
                  const words = (tour ?? "").replace(/^Try:\s*/, "");
                  const ask_ = words.charAt(0).toLocaleUpperCase() + words.slice(1);
                  setText(ask_);
                  ask(ask_);
                }}
              >
                {tour}
              </Chip>
              <button type="button" class="tour-x" data-part="tour-dismiss" aria-label="Dismiss the tip" onClick={endTour}>
                ×
              </button>
            </div>
            <span class="tour-pointer" aria-hidden="true" />
          </div>
        )}
        {shown && waiting > 0 && (
          <p class="queue-cue" data-part="queue-cue">
            {waiting === 1 ? "1 more card waiting" : `${waiting} more cards waiting`}
          </p>
        )}
        <div class="cards" ref={cardsRef} aria-live="polite">
          {shown && (
            <CardView
              key={shown.key}
              card={shown.card}
              cardKey={shown.key}
              armed={armed === shown.key}
              busy={busy?.key === shown.key ? busy.what : null}
              note={note?.key === shown.key ? note.text : null}
              headingRef={headingRef}
              canRetry={shown.origin === "ask" && lastAsk.current !== null}
              asker={shown.asker}
              onDown={() => {
                downRef.current = shown.key;
              }}
              act={act}
              on={{
                approve,
                approveAlways,
                notNow,
                undo,
                close,
                start: startAssistant,
                retry: () => ask(lastAsk.current ?? ""),
                settings: (key) =>
                  fromCard(key, call({ call: "shell_open", args: { target: "control_centre" } }), false),
              }}
            />
          )}
        </div>
      </div>
      <nav
        class="dock"
        ref={dockRef}
        aria-label="Dock"
        // Hover text (window titles) never reaches the assistant (PAP).
        data-pap-no-title=""
        data-autohide={autohide ? "true" : "false"}
        data-shown={visible ? "true" : "false"}
        aria-hidden={away ? "true" : undefined}
        inert={away}
      >
        <div
          class="glass"
          ref={glassRef}
          aria-hidden="true"
          style={glass ? { backgroundImage: `url(${glass})` } : undefined}
        />
        <form
          class="ask"
          onSubmit={(e) => {
            e.preventDefault();
            ask(text);
          }}
        >
          <span class="spark" aria-hidden="true">
            <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
              <path d="M12 3l2.2 5.3L20 10.5l-5.8 2.2L12 18l-2.2-5.3L4 10.5l5.8-2.2z" />
            </svg>
          </span>
          <label class="sr-only" for="ask">
            Ask the computer
          </label>
          <input
            id="ask"
            ref={inputRef}
            type="text"
            autocomplete="off"
            spellcheck={false}
            placeholder={placeholder}
            value={text}
            // A draft is the person's until they ask: never read (PAP).
            data-pap-no-value=""
            onInput={(e) => setText(e.currentTarget.value)}
            onFocus={() => setAskFocused(!quietFocus.current)}
            onBlur={() => {
              setAskFocused(false);
              if (text === "") setPlaceholder(DEFAULT_PLACEHOLDER);
            }}
          />
          <button type="button" class="mic" aria-label="Speak instead" onClick={() => say("Voice is coming soon")}>
            <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true">
              <rect x="9" y="3" width="6" height="12" rx="3" />
              <path d="M5 11a7 7 0 0 0 14 0M12 18v3" />
            </svg>
          </button>
        </form>
        {apps.length > 0 && <span class="sep" aria-hidden="true" />}
        <ul class="apps" aria-label="Apps">
          {apps.map((app, i) => {
            const open = app.windows.length > 0;
            return (
              // A never-show app is left out of what the assistant reads.
              <li key={`${app.desktop_id ?? ""}:${i}`} data-pap-omit={app.never_show ? "" : undefined}>
                <button
                  type="button"
                  class="app"
                  data-part="app"
                  data-running={open ? "true" : "false"}
                  data-active={app.active_window !== null ? "true" : "false"}
                  aria-label={open ? `${app.name}, open` : app.name}
                  title={app.detail ?? app.name}
                  onClick={() => openApp(app)}
                >
                  <AppIcon class="tile" name={app.name} icon={appIconKey(app.desktop_id)} />
                  {open && <span class="dot" aria-hidden="true" />}
                </button>
              </li>
            );
          })}
        </ul>
        <span class="sep" aria-hidden="true" />
        <button type="button" class="app overview-btn" aria-label="Overview" title="Overview" onClick={openOverview}>
          <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" aria-hidden="true">
            <rect x="3" y="4" width="8" height="7" rx="1.5" />
            <rect x="13" y="4" width="8" height="7" rx="1.5" />
            <rect x="3" y="14" width="8" height="6" rx="1.5" />
            <rect x="13" y="14" width="8" height="6" rx="1.5" />
          </svg>
        </button>
        <button type="button" class="app all-apps" aria-label="All apps" title="All apps" onClick={openAppsGrid}>
          <svg width="22" height="22" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
            <circle cx="6" cy="6" r="2" />
            <circle cx="12" cy="6" r="2" />
            <circle cx="18" cy="6" r="2" />
            <circle cx="6" cy="12" r="2" />
            <circle cx="12" cy="12" r="2" />
            <circle cx="18" cy="12" r="2" />
            <circle cx="6" cy="18" r="2" />
            <circle cx="12" cy="18" r="2" />
            <circle cx="18" cy="18" r="2" />
          </svg>
        </button>
      </nav>
    </>
  );
}

type Handlers = {
  approve(key: number, id: string): void;
  approveAlways(key: number, id: string): void;
  notNow(key: number, id: string): void;
  undo(key: number, changeId: string): void;
  close(key: number): void;
  start(key: number): void;
  retry(): void;
  settings(key: number): void;
};

type CardProps = {
  card: AgentCard;
  cardKey: number;
  armed: boolean;
  busy: Busy;
  note: string | null;
  headingRef: RefObject<HTMLHeadingElement | null>;
  canRetry: boolean;
  asker?: string;
  onDown(): void;
  act(key: number, fn: () => void): (e: MouseEvent) => void;
  on: Handlers;
};

function CardView({ card, cardKey, armed, busy, note, headingRef, canRetry, asker, onDown, act, on }: CardProps) {
  const k = cardKey;
  /** A card button: unavailable (and dimmed) until the card is armed. */
  const btn = (label: string, fn: () => void, opts: { primary?: boolean; working?: boolean } = {}) => (
    <Button
      primary={opts.primary}
      busy={!armed || opts.working}
      class={armed ? undefined : "arming"}
      onClick={act(k, fn)}
    >
      {label}
    </Button>
  );
  const closeBtn = btn("Close", () => on.close(k));
  const noteLine = note && (
    <p class="card-note" role="alert">
      {note}
    </p>
  );
  const frame = (
    kind: string,
    heading: string,
    body: ComponentChildren,
    actions?: ComponentChildren,
    place?: Where | null,
  ) => (
    <Card
      kind={kind}
      place={place}
      heading={heading}
      headingRef={headingRef}
      actions={actions}
      armed={armed}
      onDown={onDown}
      asker={asker}
      clamp={kind === "needs_approval"}
    >
      {body}
    </Card>
  );
  switch (card.kind) {
    case "working": {
      const heading =
        card.place === "device"
          ? "Working on this device…"
          : card.place === "cloud"
            ? "Working in the cloud…"
            : "Thinking…";
      return frame("working", heading, <span class={`pulse ${card.place ?? "thinking"}`} aria-hidden="true">
          <LogoMark size={20} thinking />
        </span>);
    }
    case "done":
      return frame(
        "done",
        card.message,
        noteLine,
        <>
          {card.change_id !== null && btn("Undo", () => on.undo(k, card.change_id!), { working: busy === "undo" })}
          {closeBtn}
        </>,
        card.place,
      );
    case "needs_approval": {
      const answering = busy === "approve";
      return frame(
        "needs_approval",
        card.summary,
        <>
          {card.picture && <Shot png={card.picture} />}
          <Details items={card.details} />
          {card.not_run.length > 0 && (
            <div class="not-run" data-part="not-run">
              <p class="label">Not run yet</p>
              <ul tabIndex={0} aria-label="Not run yet">
                {card.not_run.map((d, i) => (
                  <li key={i} dir="auto">
                    {d}
                  </li>
                ))}
              </ul>
            </div>
          )}
          {noteLine}
        </>,
        <>
          {btn(card.approve_label, () => on.approve(k, card.id), { primary: true, working: answering })}
          {card.always_label && btn(card.always_label, () => on.approveAlways(k, card.id), { working: answering })}
          {btn(card.decline_label ?? "Not now", () => on.notNow(k, card.id), { working: answering })}
        </>,
        card.place,
      );
    }
    case "refused":
      return frame("refused", card.message, noteLine, closeBtn);
    case "error":
      return frame(
        "error",
        card.message,
        noteLine,
        <>
          {canRetry && btn("Try again", on.retry)}
          {closeBtn}
        </>,
      );
    case "assistant_off":
      return card.safe_mode === null
        ? frame(
            "assistant_off",
            "Plutos's assistant isn't running",
            <>
              <p class="card-body">Asks wait until it's back. Your apps and files are fine.</p>
              {noteLine}
            </>,
            <>
              {btn(busy === "start" ? "Starting…" : "Start it", () => on.start(k), {
                primary: true,
                working: busy === "start",
              })}
              {closeBtn}
            </>,
          )
        : frame(
            "safe_mode",
            card.safe_mode,
            noteLine,
            <>
              {btn("Check my settings", () => on.settings(k), { primary: true })}
              {closeBtn}
            </>,
          );
    case "assistant_too_old":
      return frame("assistant_too_old", "Plutos's assistant needs an update.", noteLine, closeBtn);
  }
}

/** What a risky screen step would press, as it is on this screen now
 * (agentd's PNG, already checked to be base64 by the shell). Drawn on a
 * canvas from the bytes, so no URL is ever loaded. A picture that can't be
 * read leaves an empty box. Only this computer's card has one. */
function pngBytes(b64: string) {
  try {
    return Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
  } catch {
    return null;
  }
}

function Shot({ png }: { png: string }) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    let live = true;
    const bytes = pngBytes(png);
    if (!bytes) return;
    void createImageBitmap(new Blob([bytes], { type: "image/png" }))
      .then((bmp) => {
        const c = ref.current;
        if (live && c) {
          c.width = bmp.width;
          c.height = bmp.height;
          c.getContext("2d")?.drawImage(bmp, 0, 0);
          c.dataset.drawn = "true";
        }
        bmp.close();
      })
      .catch(() => undefined);
    return () => {
      live = false;
    };
  }, [png]);
  return (
    <figure class="card-shot" data-part="shot">
      <canvas ref={ref} width={0} height={0} role="img" aria-label="The button, as on your screen when I asked" />
      <figcaption>On your screen when I asked</figcaption>
    </figure>
  );
}

/** An approval's exact list: always its first items in view, scrollable
 * from the keyboard, and saying how many more are below. */
function Details({ items }: { items: string[] }) {
  const ref = useRef<HTMLUListElement>(null);
  const [more, setMore] = useState(0);
  useLayoutEffect(() => {
    const ul = ref.current;
    if (!ul) return;
    const count = () => {
      const bottom = ul.getBoundingClientRect().bottom;
      let below = 0;
      for (const li of Array.from(ul.children)) {
        if (li.getBoundingClientRect().bottom > bottom + 1) below++;
      }
      setMore(below);
    };
    count();
    ul.addEventListener("scroll", count);
    const ro = new ResizeObserver(count);
    ro.observe(ul);
    return () => {
      ul.removeEventListener("scroll", count);
      ro.disconnect();
    };
  }, [items]);
  return (
    <>
      <ul
        class={more > 0 ? "details more" : "details"}
        data-part="details"
        ref={ref}
        tabIndex={0}
        aria-label="What changes"
        style={{ minHeight: `${Math.min(items.length, 3) * 40}px` }}
      >
        {items.map((d, i) => (
          <li key={i} dir="auto">
            {d}
          </li>
        ))}
      </ul>
      {more > 0 && (
        <p class="more-cue" data-part="more" aria-hidden="true">
          {`${more} more — scroll`}
        </p>
      )}
    </>
  );
}

const root = document.getElementById("root");
if (root) {
  render(<Dock />, root);
}
// What the dock shows, for the assistant to read (see-only).
startShellProvider("dock");
