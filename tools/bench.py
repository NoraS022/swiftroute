#!/usr/bin/env python3
"""Benchmark swiftroute end to end on KiCad boards: export, route, import, KiCad DRC.

    bench.py --swiftroute BIN --work DIR [--runs N] [--name NAME BOARD.kicad_pcb [-- EXPORT_OPTS...] [-- ROUTE_OPTS...]]...

Each board is copied (with its .kicad_pro) into DIR/NAME, never touched in place. For each run it
records wall time and peak memory of each stage, the checker's verdict, the nets
connected, vias, track length, and KiCad's DRC errors and unconnected items. Writes DIR/bench.md
and DIR/bench.json.

Simpler form, one board per --board option:
    bench.py --swiftroute BIN --work DIR --board NAME=PATH[:EXPORT_OPTS[:ROUTE_OPTS]] ...
(options inside the colon-separated parts are split on spaces.)
"""

import argparse
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import time

import kicad

HERE = os.path.dirname(os.path.abspath(__file__))
BRIDGE = os.path.join(HERE, "..", "bridge", "kicad_bridge.py")


def timed(cmd, cwd, log):
    """Run cmd; returns (exit code, seconds, peak resident MB of the process)."""
    t0 = time.monotonic()
    with open(log, "a") as f:
        f.write("$ " + " ".join(cmd) + "\n")
        f.flush()
        p = subprocess.Popen(cmd, cwd=cwd, stdout=f, stderr=subprocess.STDOUT)
        _, status, ru = os.wait4(p.pid, 0)
    dt = time.monotonic() - t0
    return os.waitstatus_to_exitcode(status), dt, ru.ru_maxrss / 1024


def parse_verdict(report):
    v = {}
    if not os.path.exists(report):
        return v
    for line in open(report):
        m = re.match(r"verdict clearance (\w+) connected (\d+) of (\d+)", line)
        if m:
            v["clean"] = m.group(1) == "clean"
            v["connected"], v["nets"] = int(m.group(2)), int(m.group(3))
        m = re.match(r"summary length ([\d.]+) mm, (\d+) vias", line)
        if m:
            v["length_mm"], v["vias"] = float(m.group(1)), int(m.group(2))
    return v


def drc(board, log):
    out = board.replace(".kicad_pcb", ".drc.json")
    with open(log, "a") as f:
        subprocess.run([kicad.cli(), "pcb", "drc", "--format", "json", "--severity-all", "--units", "mm", "-o", out, board],
                       stdout=f, stderr=subprocess.STDOUT)
    r = json.load(open(out))
    errors = [v for v in r.get("violations", []) if v.get("severity") == "error"]
    kinds = {}
    for v in errors:
        kinds[v["type"]] = kinds.get(v["type"], 0) + 1
    return {"drc_errors": len(errors), "drc_kinds": kinds, "unconnected": len(r.get("unconnected_items", []))}


def bench_board(name, path, export_opts, route_opts, swiftroute, work, runs):
    d = os.path.join(work, name)
    os.makedirs(d, exist_ok=True)
    log = os.path.join(d, "bench.log")
    open(log, "w").close()
    wb_only = path.endswith(".wb")
    if wb_only:
        # A swiftroute board file: route only, no KiCad steps.
        shutil.copy(path, os.path.join(d, "board.wb"))
        return route_runs(name, path, d, log, swiftroute, route_opts, runs, {"export_s": None, "export_mb": None}, {}, None)
    shutil.copy(path, os.path.join(d, "board.kicad_pcb"))
    pro = os.path.splitext(path)[0] + ".kicad_pro"
    if not os.path.exists(pro):
        # A board copied beside its project (agentbud_placed.kicad_pcb next to agentbud.kicad_pro):
        # use the folder's only project file, since net classes and rules live there.
        folder = os.path.dirname(os.path.abspath(path))
        pros = [f for f in os.listdir(folder) if f.endswith(".kicad_pro")]
        if len(pros) == 1:
            pro = os.path.join(folder, pros[0])
    if os.path.exists(pro):
        shutil.copy(pro, os.path.join(d, "board.kicad_pro"))
    # Baseline DRC of the input as given (its own tracks, if any).
    base = drc(os.path.join(d, "board.kicad_pcb"), log)
    rc, t_exp, m_exp = timed([sys.executable, BRIDGE, "export", "board.kicad_pcb", "board.wb"] + export_opts, d, log)
    if rc != 0:
        return {"name": name, "error": "export failed, see " + log}
    return route_runs(name, path, d, log, swiftroute, route_opts, runs, {"export_s": round(t_exp, 2), "export_mb": round(m_exp, 1)},
                      base, export_opts)


def route_runs(name, path, d, log, swiftroute, route_opts, runs, exp, base, export_opts):
    head = open(os.path.join(d, "board.wb")).read(4000)
    grid = re.search(r"^pitch (\d+)", head, re.M)
    rows = []
    for k in range(runs):
        out = f"run{k + 1}"
        shutil.rmtree(os.path.join(d, out), ignore_errors=True)
        rc, t_route, m_route = timed([swiftroute, "route", "board.wb", "--out", out, "--pause", "never"] + route_opts, d, log)
        v = parse_verdict(os.path.join(d, out, "report.txt"))
        row = {"run": k + 1, "exit": rc, "route_s": round(t_route, 2), "route_mb": round(m_route, 1)}
        row.update(v)
        rows.append(row)
    # Import and DRC only the last run (the routing is deterministic for a given seed).
    last = f"run{runs}"
    after = {}
    t_imp = None
    if export_opts is None:
        rc = 1
    else:
        rc, t_imp, m_imp = timed([sys.executable, BRIDGE, "import", "board.kicad_pcb", f"{last}/routes.wr",
                              f"{last}/routed.kicad_pcb", "--map", "board.wb.json"], d, log)
        t_imp = round(t_imp, 2)
    if rc == 0:
        if os.path.exists(os.path.join(d, "board.kicad_pro")):
            shutil.copy(os.path.join(d, "board.kicad_pro"), os.path.join(d, last, "routed.kicad_pro"))
        t0 = time.monotonic()
        after = drc(os.path.join(d, last, "routed.kicad_pcb"), log)
        after["drc_s"] = round(time.monotonic() - t0, 2)
    times = [r["route_s"] for r in rows]
    return {
        "name": name, "board": path, "export_opts": export_opts, "route_opts": route_opts,
        "pitch_mm": int(grid.group(1)) / 1e6 if grid else None,
        "export_s": exp["export_s"], "export_mb": exp["export_mb"],
        "route_s_median": round(statistics.median(times), 2), "route_s_min": min(times), "route_s_max": max(times),
        "route_mb": max(r["route_mb"] for r in rows),
        "import_s": t_imp, "runs": rows, "last": rows[-1], "drc_before": base, "drc_after": after,
    }


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--swiftroute", required=True)
    ap.add_argument("--work", required=True)
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--board", action="append", default=[], help="NAME=PATH[:EXPORT_OPTS[:ROUTE_OPTS]]")
    a = ap.parse_args()
    os.makedirs(a.work, exist_ok=True)
    results = []
    for spec in a.board:
        name, rest = spec.split("=", 1)
        parts = rest.split(":")
        path = parts[0]
        eo = parts[1].split() if len(parts) > 1 else []
        ro = parts[2].split() if len(parts) > 2 else []
        print(f"== {name}", flush=True)
        r = bench_board(name, path, eo, ro, os.path.abspath(a.swiftroute), a.work, a.runs)
        results.append(r)
        print(json.dumps({k: r.get(k) for k in ("export_s", "route_s_median", "route_mb", "last", "drc_after")}), flush=True)
    json.dump(results, open(os.path.join(a.work, "bench.json"), "w"), indent=1)
    lines = ["| board | pitch | export s | route s (median of runs) | peak MB | connected | vias | length mm | checker | KiCad DRC errors | unconnected (before → after) |",
             "|---|---|---|---|---|---|---|---|---|---|---|"]
    for r in results:
        if "error" in r:
            lines.append(f"| {r['name']} | {r['error']} |")
            continue
        l = r["last"]
        lines.append(f"| {r['name']} | {r['pitch_mm']} | {r['export_s']} | {r['route_s_median']} ({r['route_s_min']}–{r['route_s_max']}) | "
                     f"{r['route_mb']} | {l.get('connected')} of {l.get('nets')} | {l.get('vias')} | {l.get('length_mm')} | "
                     f"{'clean' if l.get('clean') else 'REFUSED'} | {r['drc_after'].get('drc_errors')} {r['drc_after'].get('drc_kinds') or ''} | "
                     f"{r['drc_before'].get('unconnected', '-')} → {r['drc_after'].get('unconnected', '-')} |")
    open(os.path.join(a.work, "bench.md"), "w").write("\n".join(lines) + "\n")
    print("\n".join(lines))


if __name__ == "__main__":
    main()
