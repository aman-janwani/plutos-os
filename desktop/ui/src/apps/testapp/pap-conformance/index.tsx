// The web provider's conformance target (Task 26, F31; test builds only):
// the page pap-conformance checks pap-web with. It holds what the checker's
// target must (core/pap-conformance/README.md, "The target"): keyed nodes,
// and app verbs the checker calls to make each change it wants to see.
// Opened as the test page of any app: PIKKO_APP_TEST_PAGE=testapp/pap-conformance.
//
// The checker reads the long value and the secure field's text from the
// README, so they are the same here and in the Rust reference provider
// (`probe pap-provider APP_ID reference`).
import { useEffect, useRef, useState } from "preact/hooks";
import { registerVerb } from "../../../lib/pap/verbs";
import { type AppApi, startApp } from "../../_shell";
import { done, refused, startPap } from "../../_shell/pap";

/** What the secure field holds: it must never leave the page. */
const SECRET = "conformance-secret-7f3a";
/** "00000 00001 … 05999 ": 36,000 bytes, over PAP's 32 KiB, so a snapshot
 * sends it as text deltas inside its parts. */
const LONG = Array.from({ length: 6000 }, (_, i) => `${String(i).padStart(5, "0")} `).join("");
const ROWS = 100;
/** Each row's name in a flood round is this long. */
const FLOOD_NAME = 150;
const TICK_MS = 200;

const row = (i: number, round: number) =>
  round === 0 ? `row ${i + 1}` : `row ${i + 1} ${String(round).padStart(8, "0")} `.padEnd(FLOOD_NAME, "x");

function Target({ app }: { app: AppApi }) {
  const [count, setCount] = useState(0);
  const [label, setLabel] = useState("label A");
  const [item, setItem] = useState(1);
  const [tick, setTick] = useState(0);
  const [ticking, setTicking] = useState(false);
  const [status, setStatus] = useState("ready");
  const [round, setRound] = useState(0);
  const text = useRef<HTMLTextAreaElement>(null);
  const secret = useRef<HTMLInputElement>(null);
  const long = useRef<HTMLTextAreaElement>(null);
  const custom = useRef<HTMLDivElement>(null);

  useEffect(() => {
    app.setTitle("PAP conformance");
    // Astral and other non-ASCII text, so offsets in code points, UTF-16
    // units and bytes differ.
    if (text.current) text.current.value = "Héllo 😀 wörld";
    if (secret.current) secret.current.value = SECRET;
    if (long.current) long.current.value = LONG;
    // A role no ARIA list has (JSX only takes the listed ones).
    custom.current?.setAttribute("role", "sparkline");
    const unregister = [
      registerVerb(
        {
          id: "conf.type",
          label: "Type",
          params: [
            { name: "text", kind: "string" },
            { name: "at", kind: "number" },
          ],
          risk: "change",
          undo: "none",
        },
        async (p) => {
          const ta = text.current;
          if (!ta) return refused("The field is gone.");
          // `at` counts code points, as PAP's offsets do.
          const chars = Array.from(ta.value);
          const at = Math.min(Math.max(0, Math.floor(p.at as number)), chars.length);
          ta.value = chars.slice(0, at).join("") + (p.text as string) + chars.slice(at).join("");
          ta.dispatchEvent(new Event("input", { bubbles: true }));
          return done();
        },
      ),
      registerVerb({ id: "conf.rename", label: "Rename", params: [{ name: "name", kind: "string" }], risk: "change", undo: "none" }, async (p) => {
        setLabel(p.name as string);
        return done();
      }),
      registerVerb({ id: "conf.replace", label: "Replace the item", params: [], risk: "change", undo: "none" }, async () => {
        setItem((n) => n + 1);
        return done();
      }),
      registerVerb(
        {
          id: "conf.flood",
          label: "Flood",
          params: [
            { name: "bytes", kind: "number" },
            { name: "token", kind: "string" },
          ],
          risk: "change",
          undo: "none",
        },
        async (p) => {
          // Round after round, one per frame, the rows get new names until
          // about `bytes` of them were sent; then the status says so.
          let left = Math.max(1, Math.ceil((p.bytes as number) / (ROWS * FLOOD_NAME)));
          const token = p.token as string;
          const next = () => {
            setRound((r) => r + 1);
            left -= 1;
            if (left > 0) requestAnimationFrame(next);
            else requestAnimationFrame(() => setStatus(`flooded ${token}`));
          };
          requestAnimationFrame(next);
          return done();
        },
      ),
      registerVerb({ id: "conf.tick", label: "Tick", params: [{ name: "on", kind: "boolean" }], risk: "change", undo: "none" }, async (p) => {
        setTicking(p.on as boolean);
        return done();
      }),
    ];
    startPap();
    return () => {
      for (const u of unregister) u();
    };
  }, [app]);

  useEffect(() => {
    if (!ticking) return;
    const t = setInterval(() => setTick((n) => n + 1), TICK_MS);
    return () => clearInterval(t);
  }, [ticking]);

  // Fixed sizes: a new name changes the name and nothing else.
  const fixed = "display:block;width:12em;height:1.5em;overflow:hidden;white-space:nowrap";
  return (
    <main>
      <button type="button" data-pap-key="conf.counter" onClick={() => setCount((n) => n + 1)}>
        Count up
      </button>
      <p data-pap-key="conf.count" aria-label={`count ${count}`} style={fixed}>
        count {count}
      </p>
      <textarea data-pap-key="conf.text" aria-label="Text" ref={text} rows={2} />
      <input type="password" data-pap-key="conf.secret" aria-label="Secret" ref={secret} />
      <div data-pap-key="conf.custom" aria-label="Marks" ref={custom} style={fixed} />
      <p data-pap-key="conf.label" aria-label={label} style={fixed}>
        {label}
      </p>
      <ul aria-label="Items">
        {/* A new key each time: a new element, so a new node id. */}
        <li key={item} data-pap-key="conf.item" aria-label={`item ${item}`} style={fixed}>
          item {item}
        </li>
      </ul>
      <p data-pap-key="conf.tick" aria-label={`tick ${tick}`} style={fixed}>
        tick {tick}
      </p>
      <p role="status" data-pap-key="conf.status" aria-label={status} style={fixed}>
        {status}
      </p>
      <textarea data-pap-key="conf.long" aria-label="Long" ref={long} readOnly rows={2} />
      <ul data-pap-key="conf.rows" aria-label="Rows">
        {Array.from({ length: ROWS }, (_, i) => (
          <li key={i} aria-label={row(i, round)} style={fixed}>
            {row(i, round)}
          </li>
        ))}
      </ul>
    </main>
  );
}

startApp((app) => <Target app={app} />);
