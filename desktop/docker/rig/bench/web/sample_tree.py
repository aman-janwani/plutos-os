#!/usr/bin/env python3
"""Samples a process and every process under it (the web bench, Task 44h):
Firefox, its content processes and, on the add-on path, the native host.

  sample_tree.py --pid PID --out FILE [--hz 2]

Linux only: it reads /proc. Every 1/hz seconds it appends one JSON line:

  {"t": <monotonic s>, "procs": {"<pid>": [<name>, <utime + stime>, <Pss kB>]}}

for the process and its descendants alive then. report_web.py takes each
process's own change in ticks between samples, so one that ends or starts
never skews the processor count, and sums Pss (each process's share of the
pages it shares, so shared libraries are not counted twice) for memory.
The first line is a header ({"kind": "header", "clk_tck", "hz", "pid"}),
the last an end line ({"kind": "end", "reason": "stopped" | "gone"}). It
stops on SIGTERM or SIGINT, or when the process goes.

Nothing else is read: no command line beyond the program's name, no
environment, no memory contents.
"""
import argparse
import json
import os
import signal
import sys
import time

STOP = []


def stat_fields(pid):
    with open(f"/proc/{pid}/stat") as f:
        text = f.read()
    name = text[text.index("(") + 1:text.rindex(")")]
    return name, text[text.rindex(")") + 2:].split()


def children():
    """Each process's children, by parent pid."""
    kids = {}
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            _, f = stat_fields(entry)
        except (OSError, ValueError, IndexError):
            continue
        kids.setdefault(int(f[1]), []).append(int(entry))
    return kids


def pss_kb(pid):
    try:
        with open(f"/proc/{pid}/smaps_rollup") as f:
            for line in f:
                if line.startswith("Pss:"):
                    return int(line.split()[1])
    except (OSError, ValueError):
        pass
    return 0


def sample(root):
    kids = children()
    todo, procs = [root], {}
    while todo:
        pid = todo.pop()
        try:
            name, f = stat_fields(pid)
            ticks = int(f[11]) + int(f[12])
        except (OSError, ValueError, IndexError):
            continue
        procs[str(pid)] = [name, ticks, pss_kb(pid)]
        todo.extend(kids.get(pid, []))
    return procs


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--pid", type=int, required=True)
    p.add_argument("--out", required=True)
    p.add_argument("--hz", type=float, default=2.0)
    a = p.parse_args()
    for sig in (signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, lambda *_: STOP.append(1))
    out = open(a.out, "a", buffering=1)

    def end(reason):
        out.write(json.dumps({"kind": "end", "t": time.monotonic(), "reason": reason}) + "\n")
        out.close()
        sys.exit(0)

    out.write(json.dumps({"kind": "header", "clk_tck": os.sysconf("SC_CLK_TCK"), "hz": a.hz,
                          "pid": a.pid, "t": time.monotonic()}) + "\n")
    period, nxt = 1.0 / a.hz, time.monotonic()
    while True:
        if STOP:
            end("stopped")
        procs = sample(a.pid)
        if str(a.pid) not in procs:
            end("gone")
        out.write(json.dumps({"t": time.monotonic(), "procs": procs}) + "\n")
        nxt += period
        time.sleep(max(0.0, nxt - time.monotonic()))


if __name__ == "__main__":
    main()
