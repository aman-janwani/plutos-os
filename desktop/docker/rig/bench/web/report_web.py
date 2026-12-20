#!/usr/bin/env python3
"""The web bench's report (Task 44h): Firefox read through the accessibility
bridge against Firefox read through the Plutos add-on, on the same tasks.

  report_web.py OUT
  report_web.py --self-test

OUT is run_web.sh's folder:
  steps.jsonl              agentd's bench log: one line per step; its task is
                           "<way>.<task>" (bridge.table, addon.table)
  runs.jsonl               one line per run: task, mode (the way), success
  samples/helper-*.jsonl   sample_helper.py: the input helper
  samples/firefox-*.jsonl  sample_tree.py: Firefox and every process under it
  meta.json                how it ran

How the numbers are worked out:
- A step is one model call; its time is read + build + model + action +
  settle, as report.py adds them (the time waiting for a person is not in
  it). With the scripted model the model part is about nothing, so a step's
  time is what reading and acting cost.
- Per task and way: the mean step time over every step of every run, its
  median, the parts, steps a run, bytes and tokens a step, finished runs,
  questions a run, the helper's and Firefox's processor (% of one core,
  while the session ran) and memory (the helper's RSS; Firefox's Pss summed
  over its processes, mean and peak).
- The speed ratio is the bridge's mean step time over the add-on's, per
  task; overall it is the geometric mean of the tasks' ratios (each task
  counts once, however many steps it took).
- The bar (design section 10): the add-on is at least twice as fast per
  step (overall ratio at least 2), or clearly better at finishing, which
  this report takes to mean: at least one more of the tasks finished in
  every run, and no task finished in fewer runs.
"""
import argparse
import doctest
import glob
import json
import math
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import report  # noqa: E402  (the bench's own report: its readers and helper cost)

MODES = ("bridge", "addon")
PARTS = report.PARTS
SPEED_BAR = 2.0


def load_steps(out):
    """Steps by (mode, task, run, step), from lines whose task is way.task.

    >>> import tempfile
    >>> d = tempfile.mkdtemp()
    >>> _ = open(os.path.join(d, "steps.jsonl"), "w").write("\\n".join(json.dumps(x) for x in [
    ...   {"path": "pap", "task": "addon.table", "run": 1, "step": 0, "prompt_tokens": 50},
    ...   {"path": "pap", "task": "addon.table", "run": 1, "step": 1, "read_ms": 10, "act_ms": 5,
    ...    "screen_bytes": 100, "prompt_tokens": 80},
    ...   {"path": "pap", "task": "addon.table", "run": 1, "step": 1, "act_ms": 3},
    ...   {"path": "pap", "task": "oops", "run": 1, "step": 1, "read_ms": 1}]))
    >>> steps, fixed = load_steps(d)
    >>> s = steps[("addon", "table", 1, 1)]
    >>> (s["read_ms"], s["act_ms"], s["screen_bytes"], s["prompt_tokens"]), fixed
    ((10.0, 8.0, 100, 80), {('addon', 'table', 1): 50})
    >>> len(steps)
    1
    """
    lines = []
    for l in report.load_jsonl(os.path.join(out, "steps.jsonl")):
        mode, _, task = str(l.get("task", "")).partition(".")
        if mode in MODES and task:
            # report.merge_steps keys by path: the way takes its place.
            lines.append(dict(l, path="pap", task=f"{mode}.{task}"))
    merged, fixed = report.merge_steps(lines)
    steps = {}
    for (_, label, run, n), s in merged.items():
        mode, _, task = label.partition(".")
        steps[(mode, task, run, n)] = s
    fx = {}
    for (_, label, run), v in fixed.items():
        mode, _, task = label.partition(".")
        fx[(mode, task, run)] = v
    return steps, fx


def tree_cost(samples):
    """Processor (% of one core), mean and peak Pss (MB) and seconds, from
    sample_tree.py's lines: each process's own change in ticks between two
    samples, so one that ends or starts skews nothing. None with fewer than
    two samples.

    >>> tree_cost([{"kind": "header", "clk_tck": 100},
    ...   {"t": 0, "procs": {"1": ["firefox", 100, 1024], "2": ["Web Content", 50, 1024]}},
    ...   {"t": 1, "procs": {"1": ["firefox", 150, 2048], "3": ["Web Content", 10, 1024]}},
    ...   {"t": 2, "procs": {"1": ["firefox", 160, 2048], "3": ["Web Content", 30, 1024]}}])
    {'cpu_pct': 40.0, 'pss_mb': 2.6667, 'pss_max_mb': 3.0, 'secs': 2.0}
    """
    clk, rows = 100, []
    for s in samples:
        if s.get("kind") == "header":
            clk = s.get("clk_tck") or 100
        elif "procs" in s:
            rows.append(s)
    if len(rows) < 2:
        return None
    ticks = 0
    for a, b in zip(rows, rows[1:]):
        for pid, (_, t, _) in b["procs"].items():
            before = a["procs"].get(pid)
            # A process new since the last sample counts only what it did
            # since then, which we can't know: its first sample is its base.
            if before is not None:
                ticks += max(0, t - before[1])
    secs = rows[-1]["t"] - rows[0]["t"]
    if secs <= 0:
        return None
    pss = [sum(p[2] for p in r["procs"].values()) / 1024.0 for r in rows]
    return {"cpu_pct": round(ticks / clk / secs * 100.0, 4), "pss_mb": round(sum(pss) / len(pss), 4),
            "pss_max_mb": round(max(pss), 4), "secs": round(float(secs), 4)}


def pool(costs, keys):
    """Costs as one, weighted by their seconds; peaks are the largest.

    >>> pool([{"cpu_pct": 10.0, "m": 1.0, "m_max_mb": 2.0, "secs": 1.0},
    ...       {"cpu_pct": 40.0, "m": 4.0, "m_max_mb": 9.0, "secs": 2.0}], ("cpu_pct", "m"))
    {'cpu_pct': 30.0, 'm': 3.0, 'm_max_mb': 9.0, 'secs': 3.0}
    """
    costs = [c for c in costs if c]
    if not costs:
        return None
    secs = sum(c["secs"] for c in costs)
    out = {k: round(sum(c[k] * c["secs"] for c in costs) / secs, 4) for k in keys}
    for k in costs[0]:
        if k.endswith("_max_mb"):
            out[k] = max(c[k] for c in costs)
    out["secs"] = round(secs, 4)
    return out


def median(xs):
    """
    >>> median([3, 1, 2]), median([1, 2, 3, 4]), median([])
    (2, 2.5, None)
    """
    xs = sorted(xs)
    if not xs:
        return None
    m = len(xs) // 2
    return xs[m] if len(xs) % 2 else (xs[m - 1] + xs[m]) / 2


def geomean(xs):
    """
    >>> round(geomean([1, 4]), 6), geomean([])
    (2.0, None)
    """
    xs = [x for x in xs if x and x > 0]
    return math.exp(sum(math.log(x) for x in xs) / len(xs)) if xs else None


def numbers(out):
    steps, fixed = load_steps(out)
    runs = report.load_jsonl(os.path.join(out, "runs.jsonl"))
    try:
        meta = json.load(open(os.path.join(out, "meta.json")))
    except (OSError, ValueError):
        meta = {}
    tasks = meta.get("tasks") or sorted({r["task"] for r in runs})
    cells = {}
    for task in tasks:
        for mode in MODES:
            mine = [s for (m, t, _, _), s in steps.items() if m == mode and t == task]
            rr = [r for r in runs if r.get("task") == task and r.get("mode") == mode]
            c = {"runs": len(rr), "ok": sum(1 for r in rr if r.get("success")),
                 "steps": len(mine), "questions": sum(r.get("questions", 0) for r in rr),
                 "phases": sorted({r.get("phase") for r in rr}),
                 "addon_tree": [r.get("addon_tree") for r in rr]}
            times = [sum(s[p] for p in PARTS) for s in mine]
            c["step_ms"] = report.mean(times)
            c["step_p50"] = median(times)
            for p in PARTS:
                c[p] = report.mean(s[p] for s in mine)
            c["bytes"] = report.mean(s["screen_bytes"] for s in mine)
            toks = [s["prompt_tokens"] for s in mine if s["prompt_tokens"] is not None]
            c["tokens"] = report.mean(toks)
            c["tokens_n"] = len(toks)
            c["pictures"] = sum(1 for s in mine if s["picture"])
            c["fallbacks"] = sum(1 for s in mine if s["fallback"])
            c["helper"] = report.pool_cost([report.helper_cost(report.load_jsonl(f)) for f in
                                            glob.glob(os.path.join(out, "samples", f"helper-{mode}-{task}-*.jsonl"))])
            c["firefox"] = pool([tree_cost(report.load_jsonl(f)) for f in
                                 glob.glob(os.path.join(out, "samples", f"firefox-{mode}-{task}-*.jsonl"))],
                                ("cpu_pct", "pss_mb"))
            cells[(task, mode)] = c
    return tasks, cells, meta


def ratio(a, b):
    return a / b if a and b else None


def verdict(tasks, cells):
    """The overall speed ratio, the finishing counts and whether the bar is met.

    >>> c = {("a", "bridge"): {"step_ms": 400.0, "runs": 2, "ok": 2},
    ...      ("a", "addon"): {"step_ms": 100.0, "runs": 2, "ok": 2},
    ...      ("b", "bridge"): {"step_ms": 100.0, "runs": 2, "ok": 0},
    ...      ("b", "addon"): {"step_ms": 100.0, "runs": 2, "ok": 2}}
    >>> v = verdict(["a", "b"], c)
    >>> (v["speed"], v["faster"], v["finish_bridge"], v["finish_addon"], v["finishes_better"], v["met"])
    (2.0, True, 1, 2, True, True)
    >>> c[("b", "addon")]["ok"] = 1
    >>> c[("a", "addon")]["step_ms"] = 300.0
    >>> v = verdict(["a", "b"], c)
    >>> (round(v["speed"], 3), v["faster"], v["finishes_better"], v["met"])
    (1.155, False, False, False)
    """
    rs = [ratio(cells[(t, "bridge")]["step_ms"], cells[(t, "addon")]["step_ms"]) for t in tasks]
    speed = geomean([r for r in rs if r])
    every = lambda m: sum(1 for t in tasks if cells[(t, m)]["runs"] and cells[(t, m)]["ok"] == cells[(t, m)]["runs"])
    fb, fa = every("bridge"), every("addon")
    worse = any(cells[(t, "addon")]["ok"] < cells[(t, "bridge")]["ok"] for t in tasks)
    better = fa >= fb + 1 and not worse
    faster = speed is not None and speed >= SPEED_BAR
    return {"speed": speed, "faster": faster, "finish_bridge": fb, "finish_addon": fa,
            "finishes_better": better, "met": faster or better}


def f0(x):
    return "—" if x is None else f"{x:,.0f}"


def f1(x):
    return "—" if x is None else f"{x:,.1f}"


def render(out):
    tasks, cells, meta = numbers(out)
    v = verdict(tasks, cells)
    o = []
    o.append(f"Model: {meta.get('model', '?')}. Firefox: {meta.get('firefox', '?')}. "
             f"Build: {meta.get('build', '?')}. Machine: {meta.get('machine', '?')}. "
             f"{meta.get('runs', '?')} runs of each task each way, {meta.get('date', '')}.\n")
    o.append("| Task | Way | Finished | Steps a run | Step ms (mean / median) | read + build + model + act + settle ms "
             "| Bytes a step | Tokens a step | Questions | Helper CPU, RSS | Firefox CPU, Pss (peak) |")
    o.append("|---|---|---|---|---|---|---|---|---|---|---|")
    for t in tasks:
        for m in MODES:
            c = cells[(t, m)]
            per_run = c["steps"] / c["runs"] if c["runs"] else None
            h, ff = c["helper"], c["firefox"]
            hc = "—" if not h else f"{h['cpu_pct']:.0f}%, {h['rss_mb']:.0f} MB"
            fc = "—" if not ff else f"{ff['cpu_pct']:.0f}%, {ff['pss_mb']:.0f} MB ({ff['pss_max_mb']:.0f})"
            parts = " + ".join(f0(c[p]) for p in PARTS)
            tok = "—" if not c["tokens_n"] else f0(c["tokens"])
            o.append(f"| {t} | {m} | {c['ok']}/{c['runs']} | {f1(per_run)} | {f0(c['step_ms'])} / {f0(c['step_p50'])} "
                     f"| {parts} | {f0(c['bytes'])} | {tok} | {c['questions']} | {hc} | {fc} |")
    o.append("")
    o.append("| Task | Bridge ÷ add-on, step time | Finished, bridge | Finished, add-on | Add-on's own tree reached the model |")
    o.append("|---|---|---|---|---|")
    for t in tasks:
        b, a = cells[(t, "bridge")], cells[(t, "addon")]
        r = ratio(b["step_ms"], a["step_ms"])
        seen = [x for x in a["addon_tree"] if x is not None]
        own = "—" if not seen else f"{sum(1 for x in seen if x)}/{len(seen)} runs"
        o.append(f"| {t} | {'—' if r is None else f'{r:.2f}'} | {b['ok']}/{b['runs']} | {a['ok']}/{a['runs']} | {own} |")
    o.append("")
    sp = "—" if v["speed"] is None else f"{v['speed']:.2f}"
    o.append(f"Speed: the bridge's step takes {sp} times the add-on's (geometric mean over the tasks); "
             f"the bar is {SPEED_BAR:g}: {'met' if v['faster'] else 'not met'}.")
    o.append(f"Finishing: every run finished on {v['finish_bridge']} of {len(tasks)} tasks with the bridge, "
             f"{v['finish_addon']} with the add-on: {'clearly better' if v['finishes_better'] else 'not clearly better'}.")
    o.append(f"Verdict: the add-on {'meets' if v['met'] else 'does not meet'} the bar.")
    return "\n".join(o) + "\n"


def main():
    p = argparse.ArgumentParser()
    p.add_argument("out", nargs="?")
    p.add_argument("--self-test", action="store_true")
    a = p.parse_args()
    if a.self_test:
        r = doctest.testmod()
        print(f"report_web self-test: {r.attempted} examples, {r.failed} failed")
        sys.exit(1 if r.failed else 0)
    if not a.out:
        p.error("OUT is needed")
    sys.stdout.write(render(a.out))


if __name__ == "__main__":
    main()
