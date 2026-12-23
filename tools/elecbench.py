#!/usr/bin/env python3
"""Routes boards that have an electrical spec and reports how the copper does electrically.

    elecbench.py --swiftroute BIN --out DIR [--plain] [--judge] [--export-args "..."] [--route-args "..."] CASE...

CASE is a directory with board.kicad_pcb and board.elec.json. Without --plain the spec goes to the
bridge (`export --elec`), so the router knows it. One case at a time, each router run capped at 1 GB.
"""
import argparse, json, os, shutil, subprocess, sys, time
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)


def capped(cmd, log, mem="1G", **k):
    t = time.time()
    with open(log, "w") as f:
        r = subprocess.run(["systemd-run", "--user", "--scope", "-q", "-p", f"MemoryMax={mem}", "-p", "MemorySwapMax=128M"] + cmd, stdout=f, stderr=subprocess.STDOUT, **k)
    return r.returncode, time.time() - t


def run(case, a):
    name = os.path.basename(os.path.normpath(case)); d = os.path.join(a.out, name)
    shutil.rmtree(d, ignore_errors=True); os.makedirs(d)
    for f in ("board.kicad_pcb", "board.kicad_pro", "board.elec.json"):
        if os.path.exists(os.path.join(case, f)):
            shutil.copy(os.path.join(case, f), d)
    p = lambda f: os.path.join(d, f)
    br = os.path.join(HERE, "..", "bridge", "kicad_bridge.py")
    ex = [sys.executable, br, "export", p("board.kicad_pcb"), p("board.wb")] + a.export_args.split()
    if not a.plain:
        ex += ["--elec", p("board.elec.json")]
    rc, _ = capped(ex, p("export.log"))
    if rc:
        return dict(case=name, error="export", log=open(p("export.log")).read()[-600:])
    rc, wall = capped([a.swiftroute, "route", p("board.wb"), "--out", p("out"), "--pause", "never"] + a.route_args.split(), p("route.log"))
    if rc not in (0, 4):
        return dict(case=name, error=f"route {rc}", log=open(p("route.log")).read()[-600:])
    rc, _ = capped([sys.executable, br, "import", p("board.kicad_pcb"), p("out/routes.wr"), p("routed.kicad_pcb"), "--map", p("board.wb.json")], p("import.log"))
    if rc:
        return dict(case=name, error="import", log=open(p("import.log")).read()[-600:])
    if os.path.exists(p("board.kicad_pro")):
        shutil.copy(p("board.kicad_pro"), p("routed.kicad_pro"))
    capped([sys.executable, os.path.join(HERE, "elec.py"), p("routed.kicad_pcb"), p("board.elec.json"), "--json", p("elec.json")], p("elec.log"))
    out = dict(case=name, wall=round(wall, 1), **json.load(open(p("elec.json")))["total"])
    out["by"] = json.load(open(p("elec.json")))["by"]
    if a.judge:
        capped([sys.executable, os.path.join(HERE, "judge.py"), p("routed.kicad_pcb"), p("judge.json")], p("judge.log"), "3G")
        j = json.load(open(p("judge.json"))); out["drc"] = j["drc_errors"]; out["drc_types"] = j["drc_errors_by_type"]; out["unconnected"] = j["unconnected_items"]
    return out


def row(r):
    if "error" in r:
        return f"{r['case']:10s} FAILED at {r['error']}: {r['log']}"
    by = lambda k: f"{r['by'][k]['over']}/{r['by'][k]['checks']}" if k in r["by"] else "-"
    s = (f"{r['case']:10s} {r['open']:4d} {r['over']:4d}/{r['checks']:<4d} {r['stress']:6.3f}  {by('drop'):>6s} {by('heat'):>6s} {by('via heat'):>6s} {by('noise'):>6s} "
         f"{by('inductance'):>6s} {by('bare'):>6s}  {r['loss_mw']:8.0f} {r['length_mm']:7.0f} {r['vias']:5d} {r['bare_mm']:6.0f} {r['wall']:6.1f}s")
    if "drc" in r:
        s += f"  drc {r['drc']} {r['drc_types'] or ''} unc {r['unconnected']}"
    return s


HEAD = "case       open over/checks stress    drop   heat   viaK  noise   ind.   bare   loss mW  length  vias   bare   route"
if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--swiftroute", required=True); ap.add_argument("--out", required=True); ap.add_argument("--plain", action="store_true"); ap.add_argument("--judge", action="store_true")
    ap.add_argument("--export-args", default=""); ap.add_argument("--route-args", default=""); ap.add_argument("cases", nargs="+")
    a = ap.parse_args(); os.makedirs(a.out, exist_ok=True); rows = []
    print(HEAD, flush=True)
    for c in a.cases:
        r = run(c, a); rows.append(r); print(row(r), flush=True)
    good = [r for r in rows if "error" not in r]
    if len(good) > 1:
        s = lambda k: sum(r[k] for r in good)
        print(f"total      {s('open'):4d} {s('over'):4d}/{s('checks'):<4d} {s('stress') / len(good):6.3f}  "
              + " ".join(f"{sum(r['by'].get(k, {}).get('over', 0) for r in good):6d}" for k in ("drop", "heat", "via heat", "noise", "inductance", "bare"))
              + f"  {s('loss_mw'):8.0f} {s('length_mm'):7.0f} {s('vias'):5d} {s('bare_mm'):6.0f} {s('wall'):6.1f}s")
    json.dump(rows, open(os.path.join(a.out, "summary.json"), "w"), indent=1)
