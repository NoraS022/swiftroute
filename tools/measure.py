#!/usr/bin/env python3
"""Run one command and measure it: python3 tools/measure.py OUT.json [--every S] -- CMD ARGS...

Writes wall time, CPU time (user + system, of the whole process tree), average cores in use
(CPU time / wall time), peak thread count, and the tree's resident memory: peak and time-averaged,
sampled from /proc every --every seconds (default 0.25). The command's own output goes to the
terminal. The exit status is the command's.
"""
import json
import os
import subprocess
import sys
import time


def children_map():
    kids = {}
    for name in os.listdir("/proc"):
        if not name.isdigit():
            continue
        try:
            with open(f"/proc/{name}/stat") as f:
                text = f.read()
        except OSError:
            continue
        ppid = int(text[text.rindex(")") + 2:].split()[1])
        kids.setdefault(ppid, []).append(int(name))
    return kids


def tree(root):
    kids = children_map()
    out, todo = [], [root]
    while todo:
        p = todo.pop()
        out.append(p)
        todo.extend(kids.get(p, []))
    return out


def status(pid):
    rss = threads = 0
    try:
        with open(f"/proc/{pid}/status") as f:
            for line in f:
                if line.startswith("VmRSS:"):
                    rss = int(line.split()[1]) * 1024
                elif line.startswith("Threads:"):
                    threads = int(line.split()[1])
    except OSError:
        pass
    return rss, threads


def main():
    args = sys.argv[1:]
    out = args.pop(0)
    every = 0.25
    if args[0] == "--every":
        every = float(args[1])
        args = args[2:]
    if args[0] == "--":
        args = args[1:]
    start = time.monotonic()
    p = subprocess.Popen(args)
    samples = []  # (t, rss, threads)
    while True:
        pids = tree(p.pid)
        rss = threads = 0
        for q in pids:
            r, t = status(q)
            rss += r
            threads += t
        samples.append((time.monotonic() - start, rss, threads))
        try:
            pid, st, ru = os.wait4(p.pid, os.WNOHANG)
        except ChildProcessError:
            break
        if pid:
            break
        time.sleep(every)
    wall = time.monotonic() - start
    live = [s for s in samples if s[1] > 0]
    # time-weighted mean of the sampled memory
    area = 0.0
    for a, b in zip(live, live[1:]):
        area += (b[0] - a[0]) * (a[1] + b[1]) / 2
    span = live[-1][0] - live[0][0] if len(live) > 1 else 0
    cpu = ru.ru_utime + ru.ru_stime
    res = {
        "cmd": args,
        "exit": os.waitstatus_to_exitcode(st),
        "wall_s": round(wall, 2),
        "cpu_user_s": round(ru.ru_utime, 2),
        "cpu_sys_s": round(ru.ru_stime, 2),
        "avg_cores": round(cpu / wall, 2) if wall else 0,
        "peak_threads": max(s[2] for s in samples),
        # ru_maxrss is the largest single process; the sampled peak sums the whole tree
        "peak_rss_mb": round(max(max(s[1] for s in samples), ru.ru_maxrss * 1024) / 2**20, 1),
        "mean_rss_mb": round(area / span / 2**20, 1) if span else round(live[0][1] / 2**20, 1) if live else 0,
        "samples": len(samples),
        "load_1min_at_end": os.getloadavg()[0],
    }
    with open(out, "w") as f:
        json.dump(res, f, indent=1)
    print(json.dumps({k: v for k, v in res.items() if k != "cmd"}), file=sys.stderr)
    sys.exit(res["exit"] if res["exit"] >= 0 else 1)


main()
