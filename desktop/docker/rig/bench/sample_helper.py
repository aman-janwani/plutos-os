#!/usr/bin/env python3
"""Samples the input helper's CPU, memory and wakeups (PAP benchmark, Task 7).

  sample_helper.py --out FILE (--pid PID | --name NAME [--parent PID])
                   [--hz 10] [--seconds S] [--wait S]

Linux only: it reads /proc. Every 1/hz seconds it appends one JSON line:

  {"t": <monotonic s>, "ticks": <utime + stime>, "rss_kb": <VmRSS>,
   "ctxsw": <voluntary + nonvoluntary context switches>, "threads": <n>,
   "tids": {"<tid>": <that thread's switches>, ...}}

utime and stime come from /proc/<pid>/stat (the whole process). The context
switches (the wakeups) are read per thread from /proc/<pid>/task/<tid>/status,
since /proc/<pid>/status counts the main thread only. report.py takes each
thread's own change between samples, so a thread that ends or starts never
skews the count; "ctxsw" is their total. VmRSS comes from /proc/<pid>/status.

The first line is a header ({"kind": "header", "clk_tck", "hz", "pid"}), the
last an end line ({"kind": "end", "reason": "stopped" | "gone" | "time" |
"not found"}). It stops on SIGTERM or SIGINT, when the process goes, or after
--seconds. With --name it waits up to --wait seconds (default 15) for a
process whose program is called NAME (a child of --parent, when given; the
newest if there are several).

Nothing else about the process is read or written: no command line beyond
the program's name, no environment, no memory.
"""
import argparse
import json
import os
import signal
import sys
import time

STOP = []


def stat_fields(pid):
    """The fields of /proc/<pid>/stat after the program name (field 3 on)."""
    with open(f"/proc/{pid}/stat") as f:
        text = f.read()
    # The name is in parentheses and may hold spaces or parentheses itself.
    return text[text.rindex(")") + 2:].split()


def program(pid):
    """The basename of the process's program (argv[0]), or None."""
    try:
        with open(f"/proc/{pid}/cmdline", "rb") as f:
            argv0 = f.read().split(b"\0", 1)[0]
    except OSError:
        return None
    return os.path.basename(argv0.decode("utf-8", "replace")) or None


def find(name, parent):
    """The newest process whose program is `name` (a child of `parent`)."""
    best = None
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        pid = int(entry)
        try:
            if program(pid) != name:
                continue
            f = stat_fields(pid)
        except (OSError, ValueError):
            continue
        ppid, start = int(f[1]), int(f[19])
        if parent is not None and ppid != parent:
            continue
        if best is None or start > best[1]:
            best = (pid, start)
    return best[0] if best else None


def status_value(path, key):
    with open(path) as f:
        for line in f:
            if line.startswith(key + ":"):
                return int(line.split()[1])
    return 0


def sample(pid):
    f = stat_fields(pid)
    ticks = int(f[11]) + int(f[12])  # utime, stime (fields 14 and 15)
    rss = status_value(f"/proc/{pid}/status", "VmRSS")
    tids = {}
    for tid in os.listdir(f"/proc/{pid}/task"):
        p = f"/proc/{pid}/task/{tid}/status"
        try:
            tids[tid] = (status_value(p, "voluntary_ctxt_switches")
                         + status_value(p, "nonvoluntary_ctxt_switches"))
        except OSError:
            pass  # the thread ended meanwhile
    return {"t": time.monotonic(), "ticks": ticks, "rss_kb": rss, "ctxsw": sum(tids.values()),
            "threads": len(tids), "tids": tids}


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--out", required=True)
    who = p.add_mutually_exclusive_group(required=True)
    who.add_argument("--pid", type=int)
    who.add_argument("--name")
    p.add_argument("--parent", type=int)
    p.add_argument("--hz", type=float, default=10.0)
    p.add_argument("--seconds", type=float)
    p.add_argument("--wait", type=float, default=15.0)
    a = p.parse_args()

    for sig in (signal.SIGTERM, signal.SIGINT):
        signal.signal(sig, lambda *_: STOP.append(1))

    out = open(a.out, "a", buffering=1)

    def end(reason):
        out.write(json.dumps({"kind": "end", "t": time.monotonic(), "reason": reason}) + "\n")
        out.close()
        sys.exit(0)

    pid = a.pid
    deadline = time.monotonic() + a.wait
    while pid is None:
        pid = find(a.name, a.parent)
        if pid is None:
            if STOP or time.monotonic() >= deadline:
                end("not found")
            time.sleep(0.05)

    period = 1.0 / a.hz
    out.write(json.dumps({"kind": "header", "clk_tck": os.sysconf("SC_CLK_TCK"), "hz": a.hz,
                          "pid": pid, "t": time.monotonic()}) + "\n")
    until = time.monotonic() + a.seconds if a.seconds else None
    nxt = time.monotonic()
    while True:
        if STOP:
            end("stopped")
        try:
            out.write(json.dumps(sample(pid)) + "\n")
        except (OSError, ValueError, IndexError):
            end("gone")
        if until is not None and time.monotonic() >= until:
            end("time")
        nxt += period
        time.sleep(max(0.0, nxt - time.monotonic()))


if __name__ == "__main__":
    main()
