#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright 2026 nora. This file only; the rest of SwiftRoute is under LICENSE.
"""Judge a routed board the same way whichever router made it: python3 tools/judge.py BOARD.kicad_pcb OUT.json

Works on a copy beside OUT.json (the board's .kicad_pro is copied too, since it holds the rules). Refills
every zone, runs KiCad's DRC, and counts:
- DRC errors and warnings by type;
- unconnected items;
- complete nets: nets with two or more pads and no unconnected item;
- track length, segments and vias by kind.
"""
import collections
import json
import os
import re
import shutil
import subprocess
import sys

import pcbnew

import kicad


def main():
    src, out = sys.argv[1], sys.argv[2]
    os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
    work = os.path.splitext(out)[0] + "_judged.kicad_pcb"
    shutil.copy(src, work)
    pro = os.path.splitext(src)[0] + ".kicad_pro"
    if not os.path.exists(pro):
        pros = [f for f in os.listdir(os.path.dirname(os.path.abspath(src))) if f.endswith(".kicad_pro")]
        pro = os.path.join(os.path.dirname(os.path.abspath(src)), pros[0]) if len(pros) == 1 else None
    if pro:
        shutil.copy(pro, os.path.splitext(work)[0] + ".kicad_pro")
    b = pcbnew.LoadBoard(work)
    zones = [b.GetArea(i) for i in range(b.GetAreaCount())]
    pcbnew.ZONE_FILLER(b).Fill(zones)
    pcbnew.SaveBoard(work, b)

    pads = collections.Counter()
    for fp in b.GetFootprints():
        for p in fp.Pads():
            n = p.GetNetname()
            if n and not n.startswith("unconnected-"):
                pads[n] += 1
    nets = {n for n, c in pads.items() if c >= 2}
    length = 0
    segs = 0
    vias = collections.Counter()
    for t in b.GetTracks():
        k = t.GetClass()
        if k == "PCB_VIA":
            vt = t.GetViaType()
            vias["through" if vt == pcbnew.VIATYPE_THROUGH else "micro" if vt == pcbnew.VIATYPE_MICROVIA else "blind"] += 1
        else:
            segs += 1
            length += t.GetLength()

    rpt = os.path.splitext(out)[0] + "_drc.json"
    subprocess.run([kicad.cli(), "pcb", "drc", "--format", "json", "--severity-all", "-o", rpt, work],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    d = json.load(open(rpt))
    errors = collections.Counter()
    warnings = collections.Counter()
    for v in d.get("violations", []):
        (errors if v["severity"] == "error" else warnings)[v["type"]] += 1
    open_nets = collections.Counter()
    for u in d.get("unconnected_items", []):
        names = set()
        for it in u.get("items", []):
            names.update(re.findall(r"\[([^\]]+)\]", it.get("description", "")))
        for n in names & nets:
            open_nets[n] += 1
    res = {
        "board": src,
        "nets_with_2plus_pads": len(nets),
        "nets_complete": len(nets) - len(open_nets),
        "unconnected_items": len(d.get("unconnected_items", [])),
        "drc_errors": sum(errors.values()),
        "drc_errors_by_type": dict(errors.most_common()),
        "drc_warnings": sum(warnings.values()),
        "drc_warnings_by_type": dict(warnings.most_common()),
        "track_length_mm": round(length / 1e6, 1),
        "segments": segs,
        "vias": dict(vias),
        "open_nets": dict(open_nets.most_common()),
    }
    json.dump(res, open(out, "w"), indent=1)
    print(json.dumps({k: v for k, v in res.items() if k not in ("open_nets", "board", "drc_warnings_by_type")}))
    sys.stdout.flush()
    os._exit(0)


main()
