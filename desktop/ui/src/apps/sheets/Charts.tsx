// Charts: bar, line and pie, drawn as SVG from the numbers the module worked
// out. A chart's title and labels are shown as text. New charts are made from
// A1 ranges the person types (the module checks them).
import { useState } from "preact/hooks";
import type { ChartData } from "./types";

const PALETTE = ["#8ccbea", "#c98e62", "#debea5", "#8E3B22", "#6B8FA8", "#f2e27a"];
const W = 320;
const H = 180;
const PAD = 24;

const nums = (v: (number | null)[]): number[] => v.map((n) => (typeof n === "number" && Number.isFinite(n) ? n : 0));

/** Where numbers go up and down the chart: from the lowest (never above zero) to the highest (never below zero). */
function scaleOf(values: number[]) {
  const lo = Math.min(0, ...values);
  // With nothing below zero the top is at least 1, as it always was.
  const hi = lo === 0 ? Math.max(1, ...values) : Math.max(0, ...values);
  const span = hi - lo;
  const y = (v: number) => H - PAD - ((v - lo) / span) * (H - PAD * 2);
  return { y, zero: y(0), negative: lo < 0 };
}

function ZeroLine({ y }: { y: number }) {
  return <line data-part="zero" x1={PAD} x2={W - PAD} y1={y} y2={y} stroke="currentColor" stroke-opacity="0.5" stroke-width="1" />;
}

function Bars({ c }: { c: ChartData }) {
  const values = nums(c.series[0]?.values ?? []);
  const { y, zero, negative } = scaleOf(values);
  const step = (W - PAD * 2) / Math.max(1, values.length);
  return (
    <g>
      {values.map((v, i) => (
        <rect key={i} x={PAD + i * step + 2} y={Math.min(y(v), zero)} width={Math.max(1, step - 4)} height={Math.abs(zero - y(v))} fill={PALETTE[0]}>
          <title>{`${c.series[0]?.labels[i] ?? i + 1}: ${v}`}</title>
        </rect>
      ))}
      {negative && <ZeroLine y={zero} />}
    </g>
  );
}

function Line({ c }: { c: ChartData }) {
  const values = nums(c.series[0]?.values ?? []);
  const { y, zero, negative } = scaleOf(values);
  const step = (W - PAD * 2) / Math.max(1, values.length - 1);
  const pts = values.map((v, i) => `${PAD + i * step},${y(v)}`).join(" ");
  return (
    <g>
      {negative && <ZeroLine y={zero} />}
      <polyline points={pts} fill="none" stroke={PALETTE[0]} stroke-width="2" />
    </g>
  );
}

function Pie({ c }: { c: ChartData }) {
  const values = nums(c.series[0]?.values ?? []).map(Math.abs);
  const total = values.reduce((a, b) => a + b, 0);
  if (total === 0) return null;
  const cx = W / 2;
  const cy = H / 2;
  const r = H / 2 - 10;
  let angle = -Math.PI / 2;
  return (
    <g>
      {values.map((v, i) => {
        const a0 = angle;
        angle += (v / total) * Math.PI * 2;
        if (v === total) return <circle key={i} cx={cx} cy={cy} r={r} fill={PALETTE[0]} />;
        const large = angle - a0 > Math.PI ? 1 : 0;
        const d = `M${cx},${cy} L${cx + r * Math.cos(a0)},${cy + r * Math.sin(a0)} A${r},${r} 0 ${large} 1 ${cx + r * Math.cos(angle)},${cy + r * Math.sin(angle)} Z`;
        return (
          <path key={i} d={d} fill={PALETTE[i % PALETTE.length]}>
            <title>{`${c.series[0]?.labels[i] ?? i + 1}: ${v}`}</title>
          </path>
        );
      })}
    </g>
  );
}

interface Props {
  charts: ChartData[];
  onAdd(kind: "bar" | "line" | "pie", title: string, values: string, labels: string): Promise<string | null>;
  onClose(): void;
}

export function Charts(p: Props) {
  const [kind, setKind] = useState<"bar" | "line" | "pie">("bar");
  const [title, setTitle] = useState("");
  const [values, setValues] = useState("");
  const [labels, setLabels] = useState("");
  const [problem, setProblem] = useState<string | null>(null);

  return (
    <aside class="side-panel" aria-label="Charts">
      <div class="side-head">
        <h2>Charts</h2>
        <button type="button" class="quiet" onClick={p.onClose}>
          Close
        </button>
      </div>
      {p.charts.length === 0 && <p class="hint">No charts on this sheet yet.</p>}
      {p.charts.map((c, i) => (
        <figure key={i} class="chart">
          <figcaption>{c.title}</figcaption>
          <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label={`${c.kind} chart: ${c.title}`}>
            {c.kind === "bar" && <Bars c={c} />}
            {c.kind === "line" && <Line c={c} />}
            {c.kind === "pie" && <Pie c={c} />}
          </svg>
        </figure>
      ))}
      <form
        class="side-section"
        onSubmit={(e) => {
          e.preventDefault();
          void p.onAdd(kind, title, values.trim(), labels.trim()).then((m) => {
            setProblem(m);
            if (m === null) {
              setTitle("");
              setValues("");
              setLabels("");
            }
          });
        }}
      >
        <h3>Add a chart</h3>
        <label class="field-label" for="chart-kind">
          Kind
        </label>
        <select id="chart-kind" value={kind} onChange={(e) => setKind((e.target as HTMLSelectElement).value as typeof kind)}>
          <option value="bar">Bar</option>
          <option value="line">Line</option>
          <option value="pie">Pie</option>
        </select>
        <label class="field-label" for="chart-title">
          Title
        </label>
        <input id="chart-title" type="text" maxLength={200} value={title} onInput={(e) => setTitle((e.target as HTMLInputElement).value)} />
        <label class="field-label" for="chart-values">
          Numbers (for example B2:B10)
        </label>
        <input id="chart-values" type="text" maxLength={100} value={values} onInput={(e) => setValues((e.target as HTMLInputElement).value)} />
        <label class="field-label" for="chart-labels">
          Labels (optional, for example A2:A10)
        </label>
        <input id="chart-labels" type="text" maxLength={100} value={labels} onInput={(e) => setLabels((e.target as HTMLInputElement).value)} />
        <button type="submit" class="primary" aria-disabled={values.trim() === "" ? "true" : undefined}>
          Add chart
        </button>
        {problem && (
          <p class="problem" role="alert">
            {problem}
          </p>
        )}
      </form>
    </aside>
  );
}
