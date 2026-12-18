// The teach layer (PAP Task 31): the marks Plutos draws over the screen to
// show a person where to click. One full-screen surface per screen, over
// everything. The host sends `teach_marks` with rectangles in this surface's
// own points, replacing what was drawn; an empty list clears it.
//
// - arrow: points at its rectangle from outside it, nudging toward it;
// - highlight: a ring around its rectangle;
// - note: plain words near its rectangle (outside text: text nodes only);
// - steps: a ring with its number, one per step of a path.
//
// Nothing here takes a click or the keyboard: the host gives the surface no
// input region, and every element lets the pointer through too. Reduced
// motion keeps the arrow still; high contrast draws in solid colours with
// thicker lines (hc.css and teach.css).
import { render } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import "../../lib/base.css";
import "./teach.css";
import { call, on } from "../../lib/bridge";
import type { TeachMark } from "../../gen/TeachMark";
import type { TeachRect } from "../../gen/TeachRect";

/** The arrow's length along its line, and its thickness (CSS px). */
const ARROW_LEN = 72;
const ARROW_THICK = 28;
/** How far a note sits from its rectangle. */
const NOTE_GAP = 12;
/** Room a note needs below its rectangle before it goes above instead. */
const NOTE_ROOM = 96;

type Dir = "right" | "down" | "up" | "left";

/** Where an arrow comes from: the left if there is room, else from above,
 * below, then the right. Its tip touches the rectangle's edge. */
function arrowAt(r: TeachRect, w: number, h: number): { dir: Dir; tip: [number, number] } {
  const midX = r.x + r.w / 2;
  const midY = r.y + r.h / 2;
  if (r.x >= ARROW_LEN) return { dir: "right", tip: [r.x, midY] };
  if (r.y >= ARROW_LEN) return { dir: "down", tip: [midX, r.y] };
  if (h - (r.y + r.h) >= ARROW_LEN) return { dir: "up", tip: [midX, r.y + r.h] };
  if (w - (r.x + r.w) >= ARROW_LEN) return { dir: "left", tip: [r.x + r.w, midY] };
  return { dir: "right", tip: [r.x, midY] };
}

const TURN: Record<Dir, string> = { right: "0deg", down: "90deg", up: "-90deg", left: "180deg" };

function Arrow({ r }: { r: TeachRect }) {
  const { dir, tip } = arrowAt(r, window.innerWidth, window.innerHeight);
  const [x, y] = tip;
  return (
    <div
      class="mark arrow"
      data-mark="arrow"
      data-dir={dir}
      data-tip={`${Math.round(x)},${Math.round(y)}`}
      aria-hidden="true"
      style={{
        left: `${x - ARROW_LEN}px`,
        top: `${y - ARROW_THICK / 2}px`,
        width: `${ARROW_LEN}px`,
        height: `${ARROW_THICK}px`,
        rotate: TURN[dir],
      }}
    >
      <svg class="nudge" viewBox={`0 0 ${ARROW_LEN} ${ARROW_THICK}`} width={ARROW_LEN} height={ARROW_THICK}>
        <path d="M2 10 H46 V2 L70 14 L46 26 V18 H2 Z" />
      </svg>
    </div>
  );
}

function Ring({ r, kind, n }: { r: TeachRect; kind: "highlight" | "steps"; n: number }) {
  return (
    <div
      class={`mark ring ${kind}`}
      data-mark={kind}
      aria-hidden="true"
      style={{ left: `${r.x}px`, top: `${r.y}px`, width: `${r.w}px`, height: `${r.h}px` }}
    >
      {kind === "steps" && <span class="badge">{n}</span>}
    </div>
  );
}

function Note({ r, text }: { r: TeachRect; text: string }) {
  const below = r.y + r.h + NOTE_GAP;
  const fits = below + NOTE_ROOM <= window.innerHeight;
  const place = fits
    ? { top: `${below}px` }
    : { bottom: `${Math.max(0, window.innerHeight - r.y + NOTE_GAP)}px` };
  return (
    <div
      class="mark note"
      data-mark="note"
      style={{ ...place, left: `clamp(8px, ${r.x}px, calc(100% - 8px - var(--note-max)))` }}
    >
      {text}
    </div>
  );
}

/** Whether two rectangles overlap (a DOMRect against a keep-clear one). */
function touches(b: DOMRect, k: TeachRect): boolean {
  return b.left < k.x + k.w && k.x < b.right && b.top < k.y + k.h && k.y < b.bottom;
}

function Layer() {
  const [marks, setMarks] = useState<TeachMark[]>([]);
  const [keep, setKeep] = useState<TeachRect[]>([]);
  // Bumped when the text scale (or high contrast) changes a note's size.
  const [look, setLook] = useState(0);
  const notesRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    const offs = [
      on("teach_marks", (d) => {
        setMarks(d.marks);
        setKeep(d.keep_clear);
      }),
      on("a11y", () => setLook((n) => n + 1)),
    ];
    call({ call: "surface_ready" }).catch(() => undefined);
    return () => offs.forEach((off) => off());
  }, []);

  // A note is placed by the page (shifted left near the right edge, taller
  // with large text), so the page checks where it really is, before it is
  // painted: one that touches a keep-clear rectangle (a card, the bar, a
  // banner) is not shown.
  useLayoutEffect(() => {
    for (const el of notesRef.current?.querySelectorAll<HTMLElement>(".note") ?? []) {
      const b = el.getBoundingClientRect();
      const hit = keep.some((k) => touches(b, k));
      el.style.visibility = hit ? "hidden" : "";
      if (hit) el.setAttribute("aria-hidden", "true");
      else el.removeAttribute("aria-hidden");
    }
  }, [marks, keep, look]);

  const notes = marks.filter((m) => m.kind === "note");
  return (
    <>
      {marks.map((m, i) => {
        switch (m.kind) {
          case "arrow":
            return <Arrow key={i} r={m.rect} />;
          case "highlight":
            return <Ring key={i} r={m.rect} kind="highlight" n={0} />;
          case "steps":
            return <Ring key={i} r={m.rect} kind="steps" n={m.n} />;
          default:
            return null;
        }
      })}
      {/* The words are read out by a screen reader as they change. */}
      <div class="notes" role="status" aria-live="polite" ref={notesRef}>
        {notes.map((m, i) => (
          <Note key={i} r={m.rect} text={m.text} />
        ))}
      </div>
    </>
  );
}

const root = document.getElementById("root");
if (root) {
  render(<Layer />, root);
}
