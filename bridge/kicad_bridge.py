#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright 2026 nora. This file only; the rest of SwiftRoute is under LICENSE.
"""KiCad <-> swiftroute. Uses KiCad's own Python module (pcbnew), so run it with the Python that KiCad
ships with or links against.

    kicad_bridge.py export BOARD.kicad_pcb OUT.wb [options]     board -> swiftroute board file
    kicad_bridge.py import BOARD.kicad_pcb ROUTES.wr OUT.kicad_pcb [--map OUT.wb.json] [--ground NET]
    kicad_bridge.py drc BOARD.kicad_pcb [--json FILE]          KiCad's own DRC, summarised
    kicad_bridge.py spice METRICS.txt OUT.lib --board BOARD.kicad_pcb [--map OUT.wb.json]
    kicad_bridge.py spice-eval CAND_DIR... --board BOARD.kicad_pcb [--map OUT.wb.json]

Export options:
    --pitch MM           grid pitch (default: half of the smallest width + clearance)
    --keep pours|all|none  which existing tracks and vias stay (default pours: those of nets that
                         swiftroute doesn't route); `all` keeps every track and routes what is missing
    --route-planes       allow tracks on plane layers (inner layers a single pour covers)
    --guard-pours auto|all|none  keep other nets' tracks off the filled copper of poured nets, so
                         no track splits a pour; vias may pass (default auto: every poured net
                         but ground, the one with the most zone area)
    --trust-zones all|planes  which zones join a poured net's pads (default all). With planes only
                         inner planes do; pads on outer pours still get a via down, since tracks
                         may chop an outer pour
    --thermal pth|roomy|all|none  keep other nets out of the room the thermal spokes of poured pads
                         need: through-hole pads only (default); roomy, also SMD pads with no
                         other net's pad close by; all pads (blocks fine-pitch parts); none
    --pour NET           treat NET as connected by a pour (repeatable); nets with zones already are
    --route NET          route NET even though it has a zone (repeatable)
    --priority CLASS=N   routing priority of a net class (higher first)
    --noisy CLASS, --quiet CLASS   keep quiet nets away from noisy ones
    --current NET=AMPS   widen NET's tracks for this current (IPC-2221, 10 °C rise)
    --match NAME=NET,NET,...[:TOL_MM]   length-match these nets
    --pair P,N           a differential pair (pairs named X_P/X_N or X+/X- are found by themselves)

All lengths in the .wb file are integer nanometres from the board's corner; see docs/FORMATS.md.
"""

import argparse
import bisect
import json
import math
import os
import re
import subprocess
import sys

import pcbnew

sys.path.append(os.path.join(os.path.dirname(os.path.realpath(__file__)), "..", "tools"))
import kicad  # noqa: E402
from spec import expand, ohms, read as read_spec, solder_mask  # noqa: E402

NM = 1_000_000  # per mm
DRILL = 1 << 29
VIA = 1 << 30


# ---------------------------------------------------------------- helpers


def copper_layers(board):
    return list(board.GetEnabledLayers().CuStack())


def layer_bits(board, layers, item_is_on):
    bits = 0
    for k, lid in enumerate(layers):
        if item_is_on(lid):
            bits |= 1 << k
    return bits


def safe_name(name):
    s = re.sub(r"\s+", "_", name) or "_"
    return "_" + s if s.startswith("#") else s


def stackup(path):
    """(copper thicknesses by layer name, dielectric list) from the board file's text."""
    text = open(path, encoding="utf-8").read()
    m = re.search(r"\(stackup(.*?)\n\t\t\)", text, re.S)
    copper, diel = {}, []
    if not m:
        return copper, diel
    for lm in re.finditer(r'\(layer "([^"]+)"(.*?)\n\t\t\t\)', m.group(1), re.S):
        name, body = lm.group(1), lm.group(2)
        t = re.search(r"\(thickness ([0-9.]+)", body)
        e = re.search(r"\(epsilon_r ([0-9.]+)", body)
        typ = re.search(r'\(type "([^"]+)"', body)
        if typ and typ.group(1) == "copper":
            copper[name] = float(t.group(1)) if t else 0.035
        elif typ and typ.group(1) in ("core", "prepreg"):
            diel.append((name, float(t.group(1)) if t else 0.2, float(e.group(1)) if e else 4.4))
    return copper, diel


def ipc2221_width_mm(amps, copper_mm, external=True, rise_c=10.0):
    """IPC-2221: I = k·ΔT^0.44·A^0.725, A in mil². Returns the width in mm."""
    k = 0.048 if external else 0.024
    area_mil2 = (amps / (k * rise_c ** 0.44)) ** (1 / 0.725)
    thick_mil = copper_mm / 0.0254
    return area_mil2 / thick_mil * 0.0254


# ---- What the electrical spec asks of the router (docs/ELECTRICAL.md)

def electrical_needs(path, board, pads, net_names, layers, board_path):
    """From currents, switching speeds and noise limits to widths, vias, layer prices and levels."""
    spec = read_spec(path)
    S = expand(spec, net_names)
    names = [board.GetLayerName(l) for l in layers]
    copper, diel = stackup(board_path)
    nl = len(layers)
    outer = (0, nl - 1)
    t = [copper.get(n, 0.035 if k in outer else 0.0175) for k, n in enumerate(names)]
    gaps = [d[1] for d in diel]
    if len(gaps) != nl - 1:              # none in the file: JLC's usual four layers, or an even split
        gaps = [0.2104, 1.065, 0.2104] if nl == 4 else [1.5 / max(1, nl - 1)] * (nl - 1)
    z = [0.0]
    for k in range(nl - 1):
        z.append(z[-1] + gaps[k] + (t[k] + t[k + 1]) / 2)
    ground = spec.get("ground", "GND")
    bb = board.GetBoardEdgesBoundingBox()
    planes = set()
    for zone in board.Zones():
        if not zone.GetIsRuleArea() and zone.GetNetname() == ground:
            b = zone.GetBoundingBox()
            if b.GetWidth() * b.GetHeight() >= 0.6 * bb.GetWidth() * bb.GetHeight():
                planes |= {layers.index(l) for l in zone.GetLayerSet().CuStack() if l in layers}
    inner = {k for k in planes if k not in outer}
    height = []
    for k in range(nl):
        up = [min(abs(z[k] - z[q]) for q in inner if q < k)] if any(q < k for q in inner) else []
        down = [min(abs(z[k] - z[q]) for q in inner if q > k)] if any(q > k for q in inner) else []
        inv = sum(1 / h for h in up + down)
        height.append(1 / inv if inv else 2 * z[-1])
    near = [(k, k + 1, z[k + 1] - z[k]) for k in range(nl - 1)]
    rho = 1.72e-5                       # ohm mm
    rise = spec.get("heat_k", 10)
    start, want, price, elec = {}, {}, {}, {}
    by_net = {}
    for p in pads:
        by_net.setdefault(p.GetNetname(), []).append(p)
    for n, s in S.items():
        ps = by_net.get(n, [])
        if n == ground or len(ps) < 2:
            continue
        cost = [100] * nl
        vias = 1
        c = s.get("current")
        if c and c.get("from"):
            avg, peak = c["avg"], c.get("max", c["avg"])
            at = lambda p: (p.GetPosition().x / NM, p.GetPosition().y / NM)
            label = lambda p: f"{p.GetParentFootprint().GetReference()}.{p.GetNumber()}"
            # No loads named: every other pad takes the same.
            to = c.get("to") or [label(p) for p in ps if label(p) not in c["from"]]
            to = to if isinstance(to, dict) else dict.fromkeys(to, 1)
            src = [at(p) for p in ps if label(p) in c["from"]]
            dst = [(at(p), to.get(label(p), 0)) for p in ps if label(p) in to]
            if src and sum(w for _, w in dst) > 0:
                total = sum(w for _, w in dst)
                far = lambda q: min(abs(q[0] - a[0]) + abs(q[1] - a[1]) for a in src)
                # Current times distance, as if each load had its own track; the farthest as the run.
                moment = max(far(q) * (peak * w / total) for q, w in dst) + 0.5 * sum(far(q) * peak * w / total for q, w in dst) * (len(dst) > 1)
                share = avg * max(w for _, w in dst) / total if len(dst) > 1 else avg
                w = []
                for k in range(nl):
                    heat = ipc2221_width_mm(avg, t[k], k in outer, 0.6 * rise)
                    drop = rho * moment / (t[k] * 0.6 * c["drop_mv"] * 1e-3) if c.get("drop_mv") else 0
                    w.append(min(5.0, max(heat, drop)))
                want[n] = [int(x * 1000) * 1000 for x in w]
                small = min(min(p.GetSize(p.GetPrincipalLayer()).x, p.GetSize(p.GetPrincipalLayer()).y) for p in ps) / NM
                start[n] = int(min(w[0], 0.9 * small, 0.8) / 0.05) * 50000
                thin = max(t)
                cost = [min(300, int(100 * thin / x)) for x in t]
                barrel = math.pi * (0.3 + 0.02) * 0.02 * 1550.0031      # square mils of a 0.3 mm via's plating
                one = 0.024 * (0.6 * rise) ** 0.44 * barrel ** 0.725
                vias = max(1, min(6, math.ceil(max(share, 0.8 * avg) / one)))
        sw = s.get("switch"); loud = soft = 0
        if sw:
            volts = sw.get("dv", 0) / sw["tr"] * 1e-9 + (0 if "at" in sw else 4 * sw.get("di", 0) / sw["tr"] * 1e-9)
            loud = min(100, int(35 * math.sqrt(volts)))
        if "noise_mv" in s:
            r, cap = s.get("z", 50.0), s.get("c", 1e-11)
            kept = 1 - math.exp(-25e-9 / (r * cap))
            soft = min(100, int(5.5 * math.sqrt(kept * max(0.2, min(5, r / 1000)) * 1000 / s["noise_mv"])))
            soft = soft if soft >= 5 else 0
        if (s.get("fast") or soft or loud) and inner:
            for k in range(nl):
                # Ground in the track's own layer is beside it, not under it.
                if not any(q in planes for q in (k - 1, k + 1)):
                    cost[k] = cost[k] * (3 if s.get("fast") else 2)
        short = 60 if "nh" in s else 40 if soft >= 20 else 30 if loud >= 30 else 0
        elec[n] = (short, loud, soft, vias)
        if cost != [100] * nl:
            price[n] = cost
    return dict(S=S, pairs=spec.get("pairs", []), start=start, want=want, price=price, elec=elec, height=height, near=near,
                copper=t, gaps=gaps, er=[d[2] for d in diel] if len(diel) == nl - 1 else [4.4] * (nl - 1), mask=solder_mask(board_path))


def write_needs(o, needs, board, pads, ids, layers, pours, lx, ly, step):
    o.add("height", *[int(h * NM) for h in needs["height"]])
    for a, b, d in needs["near"]:
        o.add("near", a, b, int(d * NM))
    for n, (short, loud, soft, vias) in sorted(needs["elec"].items()):
        if n in ids:
            o.add("elec", safe_name(n), short, loud, soft, vias)
    for word in ("want", "price"):
        for n, v in sorted(needs[word].items()):
            if n in ids and n not in pours:
                o.add(word, safe_name(n), *v)
    # Copper that stays put makes and minds noise too: pads, and the pours of switching nets.
    for p in pads:
        e = needs["elec"].get(p.GetNetname())
        if e and (e[1] or e[2]):
            bits = layer_bits(board, layers, p.IsOnLayer)
            x, y, hw, hh, r = pad_box(p, p.GetPrincipalLayer())
            for level, kind in ((e[1], "loud"), (e[2], "soft")):
                if level and bits:
                    o.add("hum", bits, lx(x), ly(y), hw + r, hh + r, kind, level)
    noisy = [n for n in pours if needs["elec"].get(n, (0, 0, 0, 0))[1]]
    if noisy:
        pcbnew.ZONE_FILLER(board).Fill(board.Zones())
        for z in board.Zones():
            if z.GetIsRuleArea() or z.GetNetname() not in noisy:
                continue
            for lid in z.GetLayerSet().CuStack():
                if lid in layers and z.GetFilledPolysList(lid).OutlineCount():
                    k = layers.index(lid)
                    # A pour is heard on the layers beside it as well, if no plane lies between.
                    bits = 1 << k
                    for a, b, _ in needs["near"]:
                        bits |= (1 << b if a == k else 0) | (1 << a if b == k else 0)
                    for (x0, y0, x1, y1) in polygon_rects(z.GetFilledPolysList(lid), step):
                        o.add("hum", bits, lx((x0 + x1) // 2), ly((y0 + y1) // 2), (x1 - x0 + 1) // 2, (y1 - y0 + 1) // 2, "loud", needs["elec"][z.GetNetname()][1])
    # The loop that carries a switching stage's fast current is the loudest spot of all.
    for p in pads:
        sw = needs["S"].get(p.GetNetname(), {}).get("switch", {})
        if f"{p.GetParentFootprint().GetReference()}.{p.GetNumber()}" in sw.get("at", []):
            pos = p.GetPosition(); half = int(1.5 * NM)
            o.add("hum", (1 << len(layers)) - 1, lx(pos.x), ly(pos.y), half, half, "loud", 100)


class Out:
    def __init__(self):
        self.lines = []

    def add(self, *words):
        self.lines.append(" ".join(str(w) for w in words))

    def shift(self):
        """Copper may lie beyond the board's top or left edge, and the router takes no negative numbers:
        moves the file's corner so that there are none. Returns how far, as (x, y)."""
        at = {"origin": 1, "area": 1, "grid": 1, "hole": 1, "keepout": 2, "guard": 2, "hum": 2, "pad": 3, "item": 3}
        rows = [(k, l.split()) for k, l in enumerate(self.lines) if l.split()[0] in at]
        less = [max([0] + [-int(w[at[w[0]] + a]) for _, w in rows if w[0] != "origin"]) for a in (0, 1)]
        if less == [0, 0]:
            return 0, 0
        less = [-(-v // NM) * NM for v in less]
        for k, w in rows:
            i = at[w[0]]
            for j in range(i, i + (4 if w[0] == "area" else 2)):
                w[j] = str(int(w[j]) + (-1 if w[0] == "origin" else 1) * less[(j - i) % 2])
            self.lines[k] = " ".join(w)
        return tuple(less)


# ---------------------------------------------------------------- export


def write_mask(o, board, layers, pads, ids, clr, lx, ly, step):
    """Openings in the solder mask lay copper bare, and solder joins bare copper of two nets. So an
    opening over the pads of one net is closed to the tracks of the others, and one over no pad to
    every track. Returns how many openings were written."""
    count = 0
    # Tracks keep `clr` from these items anyway, and need only stay off the opening.
    less = max(0, clr - 1000)

    def write(net, k, boxes):
        for x0, y0, x1, y1 in boxes:
            o.add("item", ids.get(net, 0), 1 << k, lx((x0 + x1) // 2), ly((y0 + y1) // 2),
                  max(0, (x1 - x0 + 1) // 2 - less), max(0, (y1 - y0 + 1) // 2 - less), 0, 0)

    shapes = [g for fp in board.GetFootprints() for g in fp.GraphicalItems()] + list(board.GetDrawings())
    for mask, copper in ((pcbnew.F_Mask, pcbnew.F_Cu), (pcbnew.B_Mask, pcbnew.B_Cu)):
        if copper not in layers:
            continue
        k = layers.index(copper)
        here = [p for p in pads if p.IsOnLayer(copper)]
        # A pad may be nothing but an opening, as some test points are.
        for g in shapes + [p for p in board.GetPads() if not p.IsOnLayer(copper)]:
            if not g.IsOnLayer(mask) or not hasattr(g, "TransformShapeToPolygon"):
                continue
            poly = pcbnew.SHAPE_POLY_SET()
            g.TransformShapeToPolygon(poly, mask, 0, 5000, pcbnew.ERROR_OUTSIDE)
            poly.Simplify()
            if poly.OutlineCount() == 0:
                continue
            nets = set()
            for p in here:
                if p.GetBoundingBox().Intersects(poly.BBox()):
                    both = pad_polygon(p, copper)
                    both.BooleanIntersection(poly)
                    if both.Area() > 0:
                        nets.add(p.GetNetname())
            if len(nets) > 1:
                continue  # a jumper, say: its pads' clearances already keep others out
            write(nets.pop() if nets else "", k, rows(outlines_of(poly), max(step, poly.BBox().GetHeight() // 200))[0])
            count += 1
        for p in here:
            grow = p.GetSolderMaskExpansion(copper) if p.IsOnLayer(mask) else 0
            if grow > clr:
                x, y, hw, hh, r = pad_box(p, copper)
                o.add("item", ids.get(p.GetNetname(), 0), 1 << k, lx(x), ly(y), hw, hh, r + grow - less, 0)
                count += 1
    return count


def seg_items(x1, y1, x2, y2, r, step):
    """Items covering a straight track: one exact item along an axis, else small boxes."""
    if x1 == x2 or y1 == y2:
        lx, hx, ly, hy = min(x1, x2), max(x1, x2), min(y1, y2), max(y1, y2)
        return [((lx + hx) // 2, (ly + hy) // 2, (hx - lx + 1) // 2, (hy - ly + 1) // 2, r)]
    n = max(1, int(math.ceil(math.hypot(x2 - x1, y2 - y1) / step)))
    out = []
    for k in range(n):
        ax, ay = x1 + (x2 - x1) * k / n, y1 + (y2 - y1) * k / n
        bx, by = x1 + (x2 - x1) * (k + 1) / n, y1 + (y2 - y1) * (k + 1) / n
        lx, hx, ly, hy = math.floor(min(ax, bx)), math.ceil(max(ax, bx)), math.floor(min(ay, by)), math.ceil(max(ay, by))
        out.append(((lx + hx) // 2, (ly + hy) // 2, (hx - lx + 1) // 2, (hy - ly + 1) // 2, r))
    return out


def pad_simple(pad, layer):
    """(x, y, hw, hh, r) of a pad whose copper is exactly one rounded rectangle along the axes, or None.
    The copper need not be centred on the pad's position, which is where its hole is."""
    shape = pad.GetShape(layer)
    c = pad.ShapePos(layer)
    sx, sy = pad.GetSize(layer).x, pad.GetSize(layer).y
    if shape == pcbnew.PAD_SHAPE_CIRCLE:
        return c.x, c.y, 0, 0, (sx + 1) // 2
    deg = pad.GetOrientation().AsDegrees() % 180
    if abs(deg - 90) < 0.01:
        sx, sy = sy, sx
    elif abs(deg) > 0.01 and abs(deg - 180) > 0.01:
        return None
    if shape == pcbnew.PAD_SHAPE_OVAL:
        if sx >= sy:
            return c.x, c.y, (sx - sy + 1) // 2, 0, (sy + 1) // 2
        return c.x, c.y, 0, (sy - sx + 1) // 2, (sx + 1) // 2
    if shape == pcbnew.PAD_SHAPE_ROUNDRECT:
        rr = pad.GetRoundRectCornerRadius(layer)
        return c.x, c.y, (sx + 1) // 2 - rr, (sy + 1) // 2 - rr, rr
    if shape == pcbnew.PAD_SHAPE_RECTANGLE:
        return c.x, c.y, (sx + 1) // 2, (sy + 1) // 2, 0
    return None


def pad_polygon(pad, layer, error=pcbnew.ERROR_OUTSIDE):
    poly = pcbnew.SHAPE_POLY_SET()
    pad.TransformShapeToPolygon(poly, layer, 0, 2000, error)
    poly.Simplify()
    return poly


def pad_box(pad, layer):
    """(x, y, hw, hh, r): one rounded rectangle that contains the pad's copper."""
    one = pad_simple(pad, layer)
    if one:
        return one
    bb = pad_polygon(pad, layer).BBox()
    return bb.GetCenter().x, bb.GetCenter().y, (bb.GetWidth() + 1) // 2 + 1, (bb.GetHeight() + 1) // 2 + 1, 0


def outlines_of(poly):
    out = []
    for k in range(poly.OutlineCount()):
        for line in [poly.Outline(k)] + [poly.Hole(k, h) for h in range(poly.HoleCount(k))]:
            pts = [(line.CPoint(i).x, line.CPoint(i).y) for i in range(line.PointCount())]
            if len(pts) >= 3:
                out.append(pts)
    return out


def rows(outlines, step):
    """Rows of a shape (even-odd): (outer, inner) lists of (x0, y0, x1, y1). The outer boxes cover
    the shape, the inner ones lie inside it. The same as `rows` in router/src/dsn.rs."""
    ys = sorted({y for o in outlines for _, y in o})
    edges = []
    for o in outlines:
        for (ax, ay), (bx, by) in zip(o, o[1:] + o[:1]):
            if ay != by:
                edges.append((ax, ay, bx, by) if ay < by else (bx, by, ax, ay))
    done = []  # (y0, y1, [[outer left, outer right, inner left, inner right]])
    for ya0, yb0 in zip(ys, ys[1:]):
        cross = [e for e in edges if e[1] <= ya0 and e[3] >= yb0]
        n = max(1, math.ceil((yb0 - ya0) / step)) if any(e[0] != e[2] for e in cross) else 1
        cuts = [ya0 + (yb0 - ya0) * k // n for k in range(n + 1)]
        for ya, yb in zip(cuts, cuts[1:]):
            at = lambda e, y: e[0] + (e[2] - e[0]) * (y - e[1]) / (e[3] - e[1])
            xs = sorted(((at(e, ya), at(e, yb)) for e in cross), key=sum)
            spans = [[min(p), max(q), max(p), min(q)] for p, q in zip(xs[::2], xs[1::2])]
            if done and yb - done[-1][0] <= step and len(done[-1][2]) == len(spans) and all(a[0] < b[1] and b[0] < a[1] for a, b in zip(done[-1][2], spans)):
                last = done.pop()
                spans = [[min(a[0], b[0]), max(a[1], b[1]), max(a[2], b[2]), min(a[3], b[3])] for a, b in zip(last[2], spans)]
                ya = last[0]
            done.append((ya, yb, spans))
    outer = [(math.floor(s[0]), ya, math.ceil(s[1]), yb) for ya, yb, spans in done for s in spans]
    inner = [(math.ceil(s[2]), ya, math.floor(s[3]), yb) for ya, yb, spans in done for s in spans if math.floor(s[3]) - math.ceil(s[2]) >= 2]
    return outer, inner


def pad_pieces(pad, layer):
    """(land, cover), each a list of (x, y, hw, hh, r). A track may end on a `land` piece: they lie on
    the pad's copper. `cover` pieces contain all of it; the list is empty if `land` does already."""
    one = pad_simple(pad, layer)
    if one:
        return [one], []
    narrow = min(pad.GetSize(layer).x, pad.GetSize(layer).y)
    bb = pad_polygon(pad, layer).BBox()
    if pad.GetShape(layer) == pcbnew.PAD_SHAPE_CUSTOM:
        narrow = min(bb.GetWidth(), bb.GetHeight())
    # Fine rows on a fine pin, where every bit of room counts, and no more than about 80 of them.
    step = max(10_000, min(50_000, narrow // 16), bb.GetHeight() // 80)
    box = lambda b: ((b[0] + b[2]) // 2, (b[1] + b[3]) // 2, (b[2] - b[0] + 1) // 2, (b[3] - b[1] + 1) // 2, 0)
    cover = [box(b) for b in rows(outlines_of(pad_polygon(pad, layer)), step)[0]]
    # Rows touch their neighbours, so the pad stays one piece of copper to the checker.
    land = [box(b) for b in rows(outlines_of(pad_polygon(pad, layer, pcbnew.ERROR_INSIDE)), step)[1]]
    # The piece under the pad's own point first: tracks aim at it.
    c = pad.GetPosition() if pad.GetShape(layer) == pcbnew.PAD_SHAPE_CUSTOM else pad.ShapePos(layer)
    land.sort(key=lambda i: (max(0, abs(i[0] - c.x) - i[2]) + max(0, abs(i[1] - c.y) - i[3]), abs(i[1] - c.y)))
    return (land, cover) if land else (cover, [])


def tie_split(rect, tie_pads):
    """A box of a net tie's bridge, cut halfway between two pads if each end is nearer another one."""
    x0, y0, x1, y1 = rect
    near = lambda x, y: min(tie_pads, key=lambda p: (p.GetPosition().x - x) ** 2 + (p.GetPosition().y - y) ** 2)
    mx, my = (x0 + x1) // 2, (y0 + y1) // 2
    flat = near(x0, my) is not near(x1, my)
    p, q = (near(x0, my), near(x1, my)) if flat else (near(mx, y0), near(mx, y1))
    a, b = p.GetPosition(), q.GetPosition()
    cut = (a.x + b.x) // 2 if flat else (a.y + b.y) // 2
    if p.GetNetCode() == q.GetNetCode() or not (x0 < cut < x1 if flat else y0 < cut < y1):
        return [rect]
    return [(x0, y0, cut, y1), (cut, y0, x1, y1)] if flat else [(x0, y0, x1, cut), (x0, cut, x1, y1)]


def tie_end(p, box, others, room):
    """The part of a net tie's pad (x, y, hw, hh, r) where a track may start. The pads of a small tie touch, so
    a track from the middle of one comes too close to the other: it has to start at the far end. None if the
    middle will do. `room`: from a track's middle to copper of another net."""
    x, y, hw, hh, r = box
    for q in others:
        b = q.GetBoundingBox()
        dx = max(b.GetLeft() - x, x - b.GetRight(), 0)
        dy = max(b.GetTop() - y, y - b.GetBottom(), 0)
        if q.GetNetCode() == p.GetNetCode() or max(dx, dy) >= room:
            continue
        flat = dx >= dy
        half = (hw if flat else hh) + r
        # The strip's middle is `room` away from the other pad, or as far as the pad goes.
        strip = max(min(half, 25_000), half + max(dx, dy) - room)
        if strip >= half:
            continue
        away = half - strip
        # A round end holds a disc there, and a square one a strip as wide as the pad.
        size = (0, 0, min(strip, hw + r, hh + r)) if r else (strip, hh, 0) if flat else (hw, strip, 0)
        if flat:
            return (x + (away if b.GetCenter().x < x else -away), y, *size)
        return (x, y + (away if b.GetCenter().y < y else -away), *size)
    return None


def polygon_rects(poly, step):
    """Rectangles (x0, y0, x1, y1) covering a SHAPE_POLY_SET, by rows of `step`."""
    bb = poly.BBox()
    x0, y0, x1, y1 = bb.GetX(), bb.GetY(), bb.GetRight(), bb.GetBottom()
    area = poly.Area() if hasattr(poly, "Area") else None
    if area is not None and area >= 0.98 * (x1 - x0) * (y1 - y0):
        return [(x0, y0, x1, y1)]
    # Each row looks along its top, middle and bottom line; each box of a row at its left, middle and right.
    # A box counts if any of the nine points lies in the shape. The crossings of all edges with those lines
    # are found first: asking KiCad point by point took up to 25 s on boards with many drawings.
    nx, ny = max(1, -(-(x1 - x0) // step)), max(1, -(-(y1 - y0) // step))
    lines = [y0 + m * step / 2 if m < 2 * ny - 1 else (y0 + (ny - 1) * step + y1) / 2 if m == 2 * ny - 1 else y1 for m in range(2 * ny + 1)]
    cross = [[] for _ in lines]
    for o in outlines_of(poly):
        for (ax, ay), (bx, by) in zip(o, o[1:] + o[:1]):
            if ay == by:
                continue
            if ay > by:
                ax, ay, bx, by = bx, by, ax, ay
            slope = (bx - ax) / (by - ay)
            m = max(0, bisect.bisect_left(lines, ay))
            while m < len(lines) and lines[m] < by:
                cross[m].append(ax + slope * (lines[m] - ay))
                m += 1
    rects = []
    for k in range(ny):
        y, yb = y0 + k * step, min(y0 + (k + 1) * step, y1)
        hit = bytearray(nx + 1)
        for m in (2 * k, 2 * k + 1, 2 * k + 2):
            xs = sorted(cross[m])
            for a, b in zip(xs[::2], xs[1::2]):
                # The sample points in [a, b], counted in half steps; the last box may be narrower.
                p, q = math.ceil((a - x0) / step * 2), math.floor((b - x0) / step * 2)
                if p <= q:
                    # Point p belongs to box p // 2, and an even one to the box before it too.
                    first, last = (p - 1) // 2 if p % 2 == 0 else p // 2, q // 2
                    for c in range(max(0, first), min(nx - 1, last) + 1):
                        hit[c] = 1
                if b >= (x0 + (nx - 1) * step + x1) / 2 >= a or a <= x1 <= b:
                    hit[nx - 1] = 1
        run = None
        for c in range(nx + 1):
            if hit[c] and run is None:
                run = c
            elif not hit[c] and run is not None:
                rects.append((x0 + run * step, y, min(x0 + c * step, x1), yb))
                run = None
    return rects


class ProjectClass:
    """A net class read from the .kicad_pro file, with the accessors of pcbnew.NETCLASS. What the class leaves
    out comes from the Default class, as in KiCad, and nothing goes below the board's own minimum (`rules`)."""

    def __init__(self, d, default, rules):
        self.d, self.default, self.rules = d, default, rules

    def _nm(self, key, fallback, least=None):
        v = self.d.get(key)
        if v is None:
            v = self.default.get(key)
        return int(round(max(fallback if v is None else v, (self.rules.get(least) or 0) if least else 0) * NM))

    def GetName(self):
        return self.d["name"]

    def GetTrackWidth(self):
        return self._nm("track_width", 0.2, "min_track_width")

    def GetClearance(self):
        return self._nm("clearance", 0.2, "min_clearance")

    def GetViaDrill(self):
        return self._nm("via_drill", 0.3, "min_through_hole_diameter")

    def GetViaDiameter(self):
        ring = int(round((self.rules.get("min_via_annular_width") or 0) * NM))
        return max(self._nm("via_diameter", 0.6, "min_via_diameter"), self.GetViaDrill() + 2 * ring)

    def GetDiffPairGap(self):
        return self._nm("diff_pair_gap", 0)


def custom_rules(board_path, layers, class_names):
    """What the board's .kicad_dru says about whole net classes: ({class: {layer index: (least, most, best)
    track width}}, {class: least clearance}, names of the rules left out, least distance between holes or 0).
    KiCad applies the last rule that fits. Rules about parts, areas or pairs of things are left out: the routed board's DRC still sees them."""
    path = os.path.splitext(board_path)[0] + ".kicad_dru"
    widths, clears, left, holes = {}, {}, [], 0
    if not os.path.exists(path):
        return widths, clears, left, holes
    text = re.sub(r"(?m)^\s*#.*$", "", open(path).read())
    tokens = re.findall(r'"(?:[^"\\]|\\.)*"|[()]|[^\s()"]+', text)
    stack = [[]]
    for t in tokens:
        if t == "(":
            stack.append([])
        elif t == ")" and len(stack) > 1:
            e = stack.pop()
            stack[-1].append(e)
        elif t != ")":
            stack[-1].append(t.strip('"') if t.startswith('"') else t)
    size = {"mm": 1, "mil": 0.0254, "in": 25.4, "um": 0.001}

    def nm(v):
        m = re.fullmatch(r"([\d.]+)(mm|mil|in|um)?", v)
        return int(round(float(m[1]) * size[m[2] or "mm"] * NM)) if m else None

    for rule in stack[0]:
        if not isinstance(rule, list) or len(rule) < 2 or rule[0] != "rule":
            continue
        get = lambda k: next((e[1:] for e in rule if isinstance(e, list) and e and e[0] == k), None)
        cond, on = (get("condition") or [None])[0], (get("layer") or [None])[0]
        named = re.fullmatch(r"\s*A\.(?:NetClass\s*==\s*|hasNetclass\()'([^']+)'\)?\s*", cond or "")
        if on in ("outer", "inner"):
            here = [k for k in range(len(layers)) if (k in (0, len(layers) - 1)) == (on == "outer")]
        else:
            here = [k for k, n in enumerate(layers) if on in (None, n)]
        known = (named or not cond) and here
        for c in [e[1:] for e in rule if isinstance(e, list) and e and e[0] == "constraint"]:
            v = {e[0]: nm(e[1]) for e in c[1:] if isinstance(e, list) and len(e) == 2}
            if known and c[0] == "track_width":
                for n in [named[1]] if named else class_names:
                    for k in here:
                        widths.setdefault(n, {})[k] = (v.get("min"), v.get("max"), v.get("opt"))
            elif known and c[0] == "clearance" and v.get("min") and not on:
                for n in [named[1]] if named else class_names:
                    clears[n] = v["min"]
            elif c[0] == "hole_to_hole" and v.get("min") and re.fullmatch(r"\s*(A\.Net(Name|Code)?\s*[!=]=\s*B\.Net(Name|Code)?\s*)?", cond or ""):
                # One distance has to do for holes of one net and of two.
                holes = max(holes, v["min"])
            elif c[0] in ("track_width", "hole_to_hole", "clearance", "hole_clearance", "edge_clearance", "via_diameter", "annular_width", "hole_size", "disallow", "diff_pair_gap", "length", "skew"):
                left.append(rule[1])
    return widths, clears, sorted(set(left)), holes


def project_classes(board_path):
    """Classes, patterns and explicit assignments from the project file beside the board."""
    pro = os.path.splitext(board_path)[0] + ".kicad_pro"
    if not os.path.exists(pro):
        return {}, [], {}
    ns = json.load(open(pro)).get("net_settings", {})
    rules = project_setting(board_path, "rules") or {}
    default = next((c for c in ns.get("classes", []) if c["name"] == "Default"), {})
    classes = {c["name"]: ProjectClass(c, default, rules) for c in ns.get("classes", [])}
    prio = {c["name"]: c.get("priority", 1 << 30) for c in ns.get("classes", [])}
    patterns = [(p["pattern"], p["netclass"], prio.get(p["netclass"], 1 << 30)) for p in ns.get("netclass_patterns") or []]
    return classes, patterns, ns.get("netclass_assignments") or {}


def project_setting(board_path, *keys):
    """A value under board.design_settings in the project file beside the board, or None."""
    pro = os.path.splitext(board_path)[0] + ".kicad_pro"
    v = json.load(open(pro)).get("board", {}).get("design_settings", {}) if os.path.exists(pro) else {}
    for k in keys:
        v = v.get(k) if isinstance(v, dict) else None
    return v


def resolve_class(net, patterns, explicit):
    import fnmatch
    if net in explicit:
        v = explicit[net]
        return v[0] if isinstance(v, list) else v
    hits = []
    for pat, cls, prio in patterns:
        rx = pat[1:-1] if len(pat) > 1 and pat.startswith("/") and pat.endswith("/") else None
        if (rx and re.fullmatch(rx, net)) or (not rx and fnmatch.fnmatchcase(net, pat)):
            hits.append((prio, cls))
    return min(hits)[1] if hits else "Default"


def choose_grid(pads, lx, ly, wmin, cmin, edge_clr, forced_mm):
    """Pitch and phase that put the most pad centrelines on the grid. A pad's narrow side is what
    matters: a pin of a fine-pitch row, narrow in y, wants its y on a grid row. Pitches range from
    a quarter of the tightest track pitch (width + clearance) to all of it; ties go to the coarser
    grid, which is faster."""
    marks = []  # (axis, local coordinate)
    for p in pads:
        if p.GetNetCode() <= 0:
            continue
        pos = p.ShapePos(p.GetPrincipalLayer())
        bb = p.GetBoundingBox()
        if bb.GetHeight() < bb.GetWidth():
            marks.append((1, ly(pos.y)))
        elif bb.GetWidth() < bb.GetHeight():
            marks.append((0, lx(pos.x)))
        else:
            marks.append((0, lx(pos.x)))
            marks.append((1, ly(pos.y)))
    tight = wmin + cmin
    if forced_mm:
        cands = [int(round(forced_mm * NM))]
    else:
        cands = sorted({c for c in range(25_000, tight + 1, 5_000)} | {tight // 2 // 1000 * 1000})
        cands = [c for c in cands if c >= max(50_000, tight // 4)]
    best = None
    for pitch in cands:
        pitch -= pitch % 2
        phases = []
        hits = 0
        for axis in (0, 1):
            count = {}
            for a, v in marks:
                if a == axis:
                    k = (v % pitch) // 5_000
                    count[k] = count.get(k, 0) + 1
            if count:
                k = max(count, key=count.get)
                hits += count[k]
                phases.append(k * 5_000)
            else:
                phases.append(0)
        # Prefer more pads on the grid, then the coarser grid (fewer cells, faster).
        score = (hits, pitch)
        if best is None or score > best[0]:
            best = (score, pitch, phases)
    _, pitch, (px, py) = best
    gx = edge_clr + (px - edge_clr) % pitch
    gy = edge_clr + (py - edge_clr) % pitch
    return pitch, gx, gy


def clip_rects(rects, x0, y0, x1, y1):
    """The parts of rectangles inside the box: keepouts beyond the board's box mean nothing, and
    the board file has no negative coordinates."""
    out = []
    for (a, b, c, d) in rects:
        a, b, c, d = max(a, x0), max(b, y0), min(c, x1), min(d, y1)
        if a < c and b < d:
            out.append((a, b, c, d))
    return out


def find_pairs(names):
    pairs = []
    for n in sorted(names):
        for p, q in (("_P", "_N"), ("+", "-"), ("_DP", "_DN"), ("P", "N"), ("DP", "DM")):
            if n.endswith(p) and n[: -len(p)] + q in names and len(n) > len(p):
                pairs.append((n, n[: -len(p)] + q))
                break
    return pairs


def export(args):
    board = pcbnew.LoadBoard(args.board)
    ds = board.GetDesignSettings()
    layers = copper_layers(board)
    names = [board.GetLayerName(l) for l in layers]
    nl = len(layers)
    all_copper = (1 << nl) - 1
    edge = board.GetBoardEdgesBoundingBox()
    ox, oy = edge.GetX(), edge.GetY()
    W, H = edge.GetWidth(), edge.GetHeight()
    edge_clr = max(ds.m_CopperEdgeClearance, 0)
    hole_clr = max(ds.m_HoleToHoleMin, 0)
    copper_t, _ = stackup(args.board)

    def lx(x):
        return x - ox

    def ly(y):
        return y - oy

    # Nets and their classes: from the project file when there is one (KiCad keeps the classes and
    # their patterns there), else from what the board knows.
    kclasses, patterns, explicit = project_classes(args.board)
    if not kclasses:
        ns = ds.m_NetSettings
        kclasses = {str(k): ns.GetNetclasses()[k] for k in ns.GetNetclasses().keys()}
        kclasses.setdefault("Default", ns.GetDefaultNetclass())
    pads = [p for fp in board.GetFootprints() for p in fp.Pads()]
    pad_count = {}
    for p in pads:
        if p.GetNetCode() > 0:
            pad_count[p.GetNetname()] = pad_count.get(p.GetNetname(), 0) + 1
    zoned = set()
    plane_layers = set()
    board_area = W * H
    for z in board.Zones():
        if z.GetIsRuleArea() or z.GetNetCode() <= 0:
            continue
        zoned.add(z.GetNetname())
        bb = z.GetBoundingBox()
        for lid in z.GetLayerSet().CuStack():
            k = layers.index(lid) if lid in layers else -1
            if 0 < k < nl - 1 and bb.GetWidth() * bb.GetHeight() >= 0.6 * board_area:
                plane_layers.add(k)
    inner_planes = set(plane_layers)
    if args.route_planes:
        plane_layers = {k for k, lid in enumerate(layers) if board.GetLayerName(lid) in args.plane_only}
    pours = (zoned | set(args.pour)) - set(args.route)

    net_names = sorted(pad_count)
    ids = {n: k + 1 for k, n in enumerate(net_names)}
    mapping = {"origin": [ox, oy], "layers": names, "nets": {str(ids[n]): n for n in net_names},
               "board": os.path.abspath(args.board), "keep": args.keep, "pours": sorted(pours)}

    # Classes: one per KiCad class in use, plus widened copies for --current.
    currents = {}
    for c in args.current:
        n, a = c.split("=")
        currents[n] = float(a)
    prio = {}
    for c in args.priority:
        n, v = c.split("=")
        prio[n] = int(v)
    used = {}
    net_class = {}
    needs = electrical_needs(args.elec, board, pads, net_names, layers, args.board) if args.elec else None
    for n in net_names:
        cname = resolve_class(n, patterns, explicit) if patterns or explicit else (board.FindNet(n).GetNetClassName() or "Default")
        cname = cname.split(",")[0]
        if cname not in kclasses:
            cname = "Default"
        if n in currents:
            outer_t = copper_t.get(names[0], 0.035)
            need = ipc2221_width_mm(currents[n], outer_t, True) * NM
            base = kclasses[cname]
            key = f"{cname}_I{currents[n]:g}A"
            used[key] = (base, max(base.GetTrackWidth(), int(math.ceil(need / 1000) * 1000)), cname)
            net_class[n] = key
        elif needs and needs["start"].get(n, 0) > kclasses[cname].GetTrackWidth() and n not in pours:
            key = f"{cname}_W{needs['start'][n] // 1000}"
            used[key] = (kclasses[cname], needs["start"][n], cname)
            net_class[n] = key
        else:
            used.setdefault(cname, (kclasses[cname], kclasses[cname].GetTrackWidth(), cname))
            net_class[n] = cname

    own_widths, own_clears, left_out, own_holes = custom_rules(args.board, names, list(kclasses))
    if left_out:
        print(f"custom rules not used, check them with KiCad's DRC: {', '.join(left_out)}", flush=True)

    def width_on(base, width, k):
        """A class's track width on a layer, with the board's custom rules."""
        least, most, best = own_widths.get(base, {}).get(k, (None, None, None))
        w = max(best or width, width if width > used_width[base] else 0)   # more for a current stays more
        w = min(w, most) if most else w
        return max(w, least) if least else w

    # Nets with an impedance get a class of their own, with the width for it on each layer.
    wide = {(z.GetNetname(), layers.index(lid)): max(z.GetLocalClearance() or 0, 0) for z in board.Zones() if not z.GetIsRuleArea() and z.GetNetname() in ids
            and z.GetBoundingBox().GetWidth() * z.GetBoundingBox().GetHeight() >= 0.6 * W * H for lid in z.GetLayerSet().CuStack() if lid in layers}
    tuned, exact, pair_gap, apart = {}, {}, {}, {}
    mates = [(p["nets"], p["ohms"], p.get("gap_mm")) for p in needs["pairs"] if p.get("ohms")] if needs else []
    asks = {n: (s["ohms"], None) for n, s in needs["S"].items() if s.get("ohms")} if needs else {}
    asks.update({n: (z, gap or 0) for two, z, gap in mates for n in two})
    for n, (z, gap) in sorted(asks.items()):
        if n not in ids or n in pours:
            continue
        cname = used[net_class[n]][2]
        base = kclasses[cname]
        if gap is not None:
            gap = max(gap or base.GetDiffPairGap() / NM, own_clears.get(cname, base.GetClearance()) / NM)
        key = f"{cname}_Z{z:g}" + (f"_{gap:g}" if gap else "")
        tuned[key] = (z, gap, cname)
        used[key] = (base, base.GetTrackWidth(), cname)
        net_class[n] = key
        needs["want"].pop(n, None)
    used = {k: v for k, v in used.items() if k in net_class.values()} if tuned else used

    def tune(grid=None):
        """Widths and gaps for the impedances; the tracks of a pair lie a whole number of cells apart."""
        for key, (z, gap, cname) in tuned.items():
            near = own_clears.get(cname, kclasses[cname].GetClearance())
            q = f"{z:g}" + (f"/{gap:g}" if gap else "") + (f"~{grid / NM:g}" if gap and grid else "")
            beside = {k: max(near, c, 1000) / NM for (_, k), c in sorted(wide.items())}
            got = ohms(names, needs["copper"], needs["gaps"], needs["er"], needs["mask"], {k for _, k in wide} | inner_planes, beside, [q])[q]
            low = project_setting(args.board, "rules", "min_track_width") or 0
            exact[key] = {}
            for k, v in got.items():
                least, most, _ = own_widths.get(cname, {}).get(k, (None, None, None))
                w = int(round(v[0] * 1000)) * 1000
                exact[key][k] = max(min(w, most or w), least or 0, int(low * NM))
                if grid and exact[key][k] != w and k not in plane_layers:
                    print(f"note: {q.split('~')[0]} ohm needs {w / NM:g} mm on {names[k]}, but the board's rules make it {exact[key][k] / NM:g}", flush=True)
            apart[key] = {k: v[1] for k, v in got.items() if len(v) > 1}
            if gap and grid and got:
                # The router rounds width and gap to whole cells: halfway between the layers' gaps suits each.
                g = [v[1] for k, v in got.items() if k not in plane_layers] or [0]
                pair_gap[key] = max(int((min(g) + max(g)) / 2 * NM), kclasses[cname].GetClearance())

    tune()
    used_width = {b: c.GetTrackWidth() for (c, _, b) in used.values()}
    clear_of = lambda c, base: own_clears.get(base, c.GetClearance())
    def width_of(key, k):
        _, width, base = used[key]
        return exact.get(key, {}).get(k) or width_on(base, width, k)

    widths = [width_of(key, k) for key in used for k in range(nl)]
    clrs = [clear_of(c, b) for (c, _, b) in used.values()]
    pitch, gx, gy = choose_grid(pads, lx, ly, min(widths), min(clrs), edge_clr, args.pitch)
    tune(pitch)
    for key, (z, gap, _) in tuned.items():
        has = ", ".join(f"{w / NM:g} mm{f' and {apart[key][k]:g} apart' if k in apart[key] else ''} on {names[k]}" for k, w in sorted(exact[key].items()) if k not in plane_layers)
        print(f"{z:g} ohm{' a pair' if gap else ''}: {has or 'no plane is near any layer, so it means nothing here'}", flush=True)
        for n in (n for n in net_names if net_class[n] == key and exact[key]):
            # Without a plane beside it a track has no steady impedance.
            cost = needs["price"].get(n, [100] * nl)
            if any(k not in exact[key] for k in range(nl)):
                needs["price"][n] = [c * (1 if k in exact[key] else 3) for k, c in enumerate(cost)]

    if pair_gap and pitch > 0.1 * NM:
        print(f"note: on this {pitch / NM:g} mm grid a pair's slanted parts lie too far apart; --pitch 0.1 or 0.05 keeps it closer to its impedance", flush=True)

    o = Out()
    o.add("wend-board 1")  # the first name; programs from before 2026-12-23 read no other. swiftroute reads both
    o.add(f"# from {os.path.basename(args.board)}; pours: {' '.join(sorted(pours)) or '-'}")
    o.add("origin", ox, oy)
    o.add("area", edge_clr, edge_clr, W - edge_clr, H - edge_clr)
    o.add("pitch", pitch)
    o.add("grid", gx, gy)
    o.add("hole_clearance", max(hole_clr, own_holes))
    neck = args.neck or project_setting(args.board, "rules", "min_track_width") or 0.127
    # As a comment, so that programs built before this line existed still read the file.
    o.add("#neck", int(round(neck * NM)))
    o.add("#copper_to_hole", max(ds.m_HoleClearance, 0))
    for k, name in enumerate(names):
        d = "h" if k % 2 == 0 else "v"
        o.add("layer", name, d, *(["plane"] if k in plane_layers else []))
    noisy, quiet = set(args.noisy), set(args.quiet)
    for key, (c, width, base) in used.items():
        words = ["class", safe_name(key), "width", width_of(key, 0), "clearance", clear_of(c, base),
                 "via", c.GetViaDiameter(), c.GetViaDrill()]
        for k in range(1, nl):
            if width_of(key, k) != width_of(key, 0):
                words += ["layer_width", k, width_of(key, k)]
        if pair_gap.get(key, c.GetDiffPairGap()) > 0:
            words += ["gap", pair_gap.get(key, c.GetDiffPairGap())]
        words += ["priority", prio.get(base, prio.get(key, 0))]
        if base in noisy or key in noisy:
            words.append("noisy")
        if base in quiet or key in quiet:
            words.append("quiet")
        o.add(*words)
    for n in net_names:
        o.add("net", ids[n], safe_name(n), safe_name(net_class[n]), *(["pour"] if n in pours else []))
    copper_mm, diel = stackup(args.board)
    if copper_mm:
        o.add("copper", *[int(copper_mm.get(n, 0.035) * 1e6) for n in names])
    if len(diel) == nl - 1:
        o.add("gaps", *[int(d[1] * 1e6) for d in diel])
    if needs:
        if tuned:
            o.add("#er", *[f"{e:g}" for e in needs["er"]])
            o.add("#mask", int(needs["mask"][0] * NM), needs["mask"][1])
        write_needs(o, needs, board, pads, ids, layers, pours, lx, ly, max(pitch // 2, 50_000))
    # Which layers each poured net has a zone on: a pad of it on none of them needs a via down.
    zone_layers = {}
    for z in board.Zones():
        if z.GetIsRuleArea() or z.GetNetCode() <= 0 or z.GetNetname() not in pours or z.GetNetname() not in ids:
            continue
        for lid in z.GetLayerSet().CuStack():
            # Under `--trust-zones planes` only an inner plane joins pads: an outer pour is a fill
            # that tracks may chop, so its pads still get a via down to a plane.
            if lid in layers and (args.trust_zones == "all" or layers.index(lid) in inner_planes):
                zone_layers.setdefault(z.GetNetname(), set()).add(names[layers.index(lid)])
    for n in sorted(zone_layers):
        for ln in sorted(zone_layers[n]):
            o.add("zone", safe_name(n), ln)
    # Every zone that covers most of the board, trusted to join pads or not (for tools/elec.py).
    for n, ln in sorted((n, names[k]) for n, k in wide):
        o.add("fill", safe_name(n), ln)
    pairs = [tuple(p.split(",")) for p in args.pair] or find_pairs(set(net_names))
    pairs += [tuple(two) for two, _, _ in mates if tuple(two) not in pairs and tuple(two)[::-1] not in pairs]
    for p, q in pairs:
        if p in ids and q in ids:
            o.add("pair", safe_name(p), safe_name(q))
    for m in args.match:
        name, rest = m.split("=")
        tol = 0.5
        if ":" in rest:
            rest, t = rest.split(":")
            tol = float(t)
        members = [safe_name(n) for n in rest.split(",") if n in ids]
        o.add("group", name, 0, int(tol * NM), *members)

    # Which existing tracks stay.
    def kept(net):
        if args.keep == "all":
            return True
        if args.keep == "none":
            return False
        return net in pours or pad_count.get(net, 0) < 2

    # Islands: with --keep all, pads joined by kept copper are one terminal.
    island_of = {}
    if args.keep == "all":
        if args.trust_zones == "planes":
            # An outer pour joins nothing under `planes`: unfill it, or its fill (from a pour
            # added before routing) would join every pad on that layer into one island.
            for z in board.Zones():
                if not z.GetIsRuleArea() and any(lid in layers and layers.index(lid) not in inner_planes for lid in z.GetLayerSet().CuStack()):
                    z.UnFill()
            board.BuildConnectivity()
        conn = board.GetConnectivity()
        for p in pads:
            if p.GetNetCode() > 0:
                island_of.setdefault(id(p), None)
        clusters = {}
        for p in pads:
            if p.GetNetCode() <= 0:
                continue
            items = conn.GetConnectedItems(p)
            key = min([p.m_Uuid.AsString()] + [i.m_Uuid.AsString() for i in items])
            clusters.setdefault(key, len(clusters) + 1)
            island_of[id(p)] = clusters[key]

    # Pads.
    lone_island = 1_000_000  # beyond the numbers of the joined ones
    for p in pads:
        net = p.GetNetname() if p.GetNetCode() > 0 else ""
        pos = p.GetPosition()
        bits = layer_bits(board, layers, p.IsOnLayer)
        if bits:
            clr = used[net_class[net]][0].GetClearance() if net in net_class else ds.m_MinClearance
            # A pad's own clearance, or else its footprint's.
            lc = p.GetLocalClearance() or p.GetParentFootprint().GetLocalClearance()
            if lc:
                clr = max(clr, lc)
            if p.GetDrillSizeX() > 0:
                # A thin ring brings the hole closer to other copper than holes may come.
                ring = min(p.GetSize(p.GetPrincipalLayer()).x - p.GetDrillSizeX(), p.GetSize(p.GetPrincipalLayer()).y - p.GetDrillSizeY()) // 2
                off = p.GetOffset(p.GetPrincipalLayer())
                clr = max(clr, ds.m_HoleClearance - max(0, ring - max(abs(off.x), abs(off.y))))
            pin = safe_name(f"{p.GetParentFootprint().GetReference()}.{p.GetNumber() or '?'}")
            # A pad may have another shape on another layer.
            shapes = {}
            for k, lid in enumerate(layers):
                if bits >> k & 1:
                    land, cover = pad_pieces(p, lid)
                    key = (tuple(land), tuple(cover))
                    shapes[key] = shapes.get(key, 0) | 1 << k
            isl = island_of.get(id(p))
            if not isl and (len(shapes) > 1 or any(len(k[0]) > 1 for k in shapes)):
                # The pieces of one pad are one terminal.
                isl = lone_island
                lone_island += 1
            fp = p.GetParentFootprint()
            if fp.IsNetTie() and net in ids and p.GetDrillSizeX() == 0:
                moved = {}
                room = max([clr] + [used[net_class[q.GetNetname()]][0].GetClearance() for q in fp.Pads() if q.GetNetname() in net_class]) + used[net_class[net]][1] // 2
                for (land, cover), on in shapes.items():
                    end = tie_end(p, land[0], [q for q in fp.Pads() if on & layer_bits(board, layers, q.IsOnLayer)], room) if len(land) == 1 else None
                    moved[((end,), (*cover, land[0])) if end else (land, cover)] = on
                shapes = moved
            for (land, cover), on in shapes.items():
                for x, y, hw, hh, r in land:
                    if net in ids:
                        # A poured net's pads are terminals too: swiftroute skips the net if every pad is on one
                        # of its zone layers, and otherwise fans the others out to the zone with vias.
                        o.add("pad", ids[net], on, lx(x), ly(y), hw, hh, r, clr, *([isl] if isl else []))
                    else:
                        # A pad on no net: copper that every net keeps clear of.
                        o.add("item", 0, on, lx(x), ly(y), hw, hh, r, clr)
                    o.add("pin", pin)
                for x, y, hw, hh, r in cover:
                    o.add("item", ids.get(net, 0), on, lx(x), ly(y), hw, hh, r, clr)
        if p.GetDrillSizeX() > 0:
            dr = (max(p.GetDrillSizeX(), p.GetDrillSizeY()) + 1) // 2
            o.add("hole", lx(pos.x), ly(pos.y), dr)
            if p.GetAttribute() == pcbnew.PAD_ATTRIB_NPTH:
                o.add("item", 0, all_copper, lx(pos.x), ly(pos.y), 0, 0, dr, ds.m_HoleClearance)

    # Copper graphics: shapes in footprints (net ties, antennas) and on the board itself. A net tie's
    # bridge touches pads of two nets; each piece of it takes the net of the pad it lies on, and the
    # rest is copper that no net may come near (net 0).
    step_g = 50_000
    shapes = [(fp, g) for fp in board.GetFootprints() for g in fp.GraphicalItems()]
    shapes += [(None, d) for d in board.GetDrawings()]
    for fp, g in shapes:
        lid = g.GetLayer()
        if lid not in layers or not hasattr(g, "TransformShapeToPolygon"):
            continue
        poly = pcbnew.SHAPE_POLY_SET()
        g.TransformShapeToPolygon(poly, lid, 0, 5000, pcbnew.ERROR_OUTSIDE)
        if poly.OutlineCount() == 0:
            continue
        bit = 1 << layers.index(lid)
        own = g.GetNetname() if hasattr(g, "GetNetCode") and g.GetNetCode() > 0 else ""
        tie_pads = [p for p in fp.Pads() if p.IsOnLayer(lid)] if fp is not None and fp.IsNetTie() else []
        rects = polygon_rects(poly, step_g)
        if tie_pads:
            rects = [part for rect in rects for part in tie_split(rect, tie_pads)]
        for (x0, y0, x1, y1) in rects:
            cx, cy = (x0 + x1) // 2, (y0 + y1) // 2
            net = own
            if tie_pads:
                # The nearer pad's net: the bridge is split between the two nets it ties.
                near = min(tie_pads, key=lambda p: (p.GetPosition().x - cx) ** 2 + (p.GetPosition().y - cy) ** 2)
                net = near.GetNetname()
            nid = ids.get(net, 0)
            clr = used[net_class[net]][0].GetClearance() if net in net_class else ds.m_MinClearance
            o.add("item", nid, bit, lx(cx), ly(cy), (x1 - x0 + 1) // 2, (y1 - y0 + 1) // 2, 0, clr)
            if tie_pads:
                # KiCad gives the bridge no net, so a via of either tied net that lands on it breaks
                # hole clearance (found on BLDC: an SH_C via inside NT3). Ban vias there, grown by
                # the hole clearance; tracks may still reach the tie's pads.
                hc = ds.m_HoleClearance
                o.add("keepout", 0, lx(cx), ly(cy), (x1 - x0 + 1) // 2 + hc, (y1 - y0 + 1) // 2 + hc, "novia")

    if args.mask != "none" and project_setting(args.board, "rule_severities", "solder_mask_bridge") != "ignore":
        mapping["mask_openings"] = write_mask(o, board, layers, pads, ids, min(clrs), lx, ly, step_g)

    # Guarded pours: a pour of a power net is copper the board relies on, and a signal track through
    # it splits it (found on BLDC: a track cut the F.Cu VBUS pour in two). Fill the zones in memory
    # and write each guarded pour's filled area as `guard` boxes: no track of another net may run
    # there, but a via may pass through (the pour fills around it; on BLDC a +13V pad boxed in on
    # F.Cu had no other way out). Guards are not copper, so the checker doesn't see them. The fill
    # already leaves room around other nets' pads. Ground, the poured net with the most zone area,
    # is meant to flow around tracks and is left unguarded under `auto`.
    if args.guard_pours != "none" and pours:
        area = {}
        for z in board.Zones():
            if not z.GetIsRuleArea() and z.GetNetCode() > 0 and z.GetNetname() in pours:
                area[z.GetNetname()] = area.get(z.GetNetname(), 0) + z.Outline().Area()
        ground = max(area, key=area.get) if area else None
        guarded = {n for n in area if args.guard_pours == "all" or n != ground}
        if guarded:
            pcbnew.ZONE_FILLER(board).Fill(board.Zones())
        count = 0
        for z in board.Zones():
            net = z.GetNetname()
            if z.GetIsRuleArea() or net not in guarded or net not in ids:
                continue
            for lid in z.GetLayerSet().CuStack():
                if lid not in layers:
                    continue
                poly = z.GetFilledPolysList(lid)
                if poly.OutlineCount() == 0:
                    continue
                for (x0, y0, x1, y1) in polygon_rects(poly, step_g):
                    cx, cy = (x0 + x1) // 2, (y0 + y1) // 2
                    o.add("guard", 1 << layers.index(lid), lx(cx), ly(cy), (x1 - x0 + 1) // 2, (y1 - y0 + 1) // 2, ids[net])
                    count += 1
        mapping["guarded_pours"] = sorted(guarded)
        mapping["guard_items"] = count

    # Thermal reliefs: a pad of a poured net connects to its zone through spokes, which need room.
    # Reserve a ring of the pad's own net around it, as wide as the zone's thermal gap plus a spoke,
    # on each layer where the net has a zone; other nets then keep their clearance from the ring.
    if args.thermal != "none":
        zone_of = {}
        for z in board.Zones():
            if z.GetIsRuleArea() or z.GetNetCode() <= 0 or z.GetNetname() not in pours:
                continue
            for lid in z.GetLayerSet().CuStack():
                if lid in layers:
                    zone_of.setdefault((z.GetNetname(), layers.index(lid)), z)
        rings = 0
        # `roomy`: SMD pads get a ring too, unless another net's pad is so close that the ring would
        # take its way in (on Agent Bud, rings on every small ground pad blocked 19 fine-pitch nets).
        boxes = {}
        for q in pads:
            bq = q.GetBoundingBox()
            for k2, lid2 in enumerate(layers):
                if q.IsOnLayer(lid2):
                    boxes.setdefault(k2, []).append((q.GetNetname(), bq.GetLeft(), bq.GetTop(), bq.GetRight(), bq.GetBottom()))

        def crowded(p, k, need):
            bp = p.GetBoundingBox()
            for (n2, l2, t2, r2, b2) in boxes.get(k, []):
                if n2 == p.GetNetname():
                    continue
                dx = max(0, l2 - bp.GetRight(), bp.GetLeft() - r2)
                dy = max(0, t2 - bp.GetBottom(), bp.GetTop() - b2)
                if dx * dx + dy * dy < need * need:
                    return True
            return False

        for p in pads:
            net = p.GetNetname() if p.GetNetCode() > 0 else ""
            pth = p.GetAttribute() == pcbnew.PAD_ATTRIB_PTH
            if net not in pours or (args.thermal == "pth" and not pth):
                continue
            for k, lid in enumerate(layers):
                z = zone_of.get((net, k))
                if z is None or not p.IsOnLayer(lid) or k in plane_layers:
                    continue
                if z.GetPadConnection() == pcbnew.ZONE_CONNECTION_FULL:
                    continue
                grow = z.GetThermalReliefGap() + z.GetThermalReliefSpokeWidth()
                if args.thermal == "roomy" and not pth and crowded(p, k, 2 * grow + ds.m_MinClearance + 2 * pitch):
                    continue
                x, y, hw, hh, r = pad_box(p, lid)
                o.add("item", ids[net], 1 << k, lx(x), ly(y), hw, hh, r + grow, ds.m_MinClearance)
                rings += 1
        mapping["thermal_rings"] = rings

    # Kept tracks and vias.
    step = 100_000  # not the pitch: a run may turn to a finer grid, and thick walls would close its gaps
    for t in board.GetTracks():
        net = t.GetNetname()
        if not kept(net):
            continue
        nid = ids.get(net, 0)
        clr = used[net_class[net]][0].GetClearance() if net in net_class else ds.m_MinClearance
        tag = "pad" if (args.keep == "all" and nid and net not in pours) else "item"
        if t.GetClass() == "PCB_VIA":
            pos = t.GetPosition()
            bits = layer_bits(board, layers, t.IsOnLayer)
            r = (t.GetWidth(layers[0]) + 1) // 2 if hasattr(t, "GetWidth") else 300_000
            isl = []
            clr = max(clr, ds.m_HoleClearance - max(0, r - (t.GetDrillValue() + 1) // 2))
            o.add(tag, nid, bits | VIA, lx(pos.x), ly(pos.y), 0, 0, r, clr, *isl)
            o.add("hole", lx(pos.x), ly(pos.y), (t.GetDrillValue() + 1) // 2)
            continue
        k = layers.index(t.GetLayer()) if t.GetLayer() in layers else -1
        if k < 0:
            continue
        r = (t.GetWidth() + 1) // 2
        s, e = t.GetStart(), t.GetEnd()
        pts = [(s.x, s.y), (e.x, e.y)]
        if t.GetClass() == "PCB_ARC":
            m = t.GetMid()
            pts = [(s.x, s.y), (m.x, m.y), (e.x, e.y)]
        for (ax, ay), (bx, by) in zip(pts, pts[1:]):
            for (x, y, hw, hh, rr) in seg_items(lx(ax), ly(ay), lx(bx), ly(by), r, step):
                o.add(tag if not (tag == "pad" and nid == 0) else "item", nid, 1 << k, x, y, hw, hh, rr, clr)

    # Rule areas, on the board and in its footprints.
    for z in list(board.Zones()) + [z for fp in board.GetFootprints() for z in fp.Zones()]:
        if not z.GetIsRuleArea():
            continue
        bits = layer_bits(board, layers, lambda lid: lid in list(z.GetLayerSet().CuStack()))
        if not z.GetDoNotAllowTracks():
            bits = 0
        novia = z.GetDoNotAllowVias()
        if not bits and not novia:
            continue
        zb = z.Outline().BBox()
        if z.Outline().Area() >= 0.999 * zb.GetWidth() * zb.GetHeight():
            # A rectangle: its box is exact.
            rects = [(zb.GetX(), zb.GetY(), zb.GetRight(), zb.GetBottom())]
        else:
            grown = pcbnew.SHAPE_POLY_SET(z.Outline())
            grown.Inflate(step, pcbnew.CORNER_STRATEGY_ROUND_ALL_CORNERS, 16)  # see the edge keepout below
            rects = polygon_rects(grown, step)
        for (x0, y0, x1, y1) in clip_rects(rects, ox, oy, ox + W, oy + H):
            o.add("keepout", bits, (lx(x0) + lx(x1)) // 2, (ly(y0) + ly(y1)) // 2,
                  (x1 - x0 + 1) // 2, (y1 - y0 + 1) // 2, *(["novia"] if novia else []))

    # A board that isn't a rectangle: keep out of what lies outside its outline.
    outline = pcbnew.SHAPE_POLY_SET()
    if board.GetBoardPolygonOutlines(outline, True) and outline.OutlineCount() > 0:
        # Any outline that isn't its own bounding box (notches, a flex neck, rounded corners):
        # even a small notch is a place the router must not go.
        if outline.Area() < W * H - 1e6:
            inv = pcbnew.SHAPE_POLY_SET()
            inv.NewOutline()
            for (x, y) in ((ox, oy), (ox + W, oy), (ox + W, oy + H), (ox, oy + H)):
                inv.Append(x, y)
            inv.BooleanSubtract(outline)
            # Grown by one sampling step more than the clearance, so the sampled rectangles below
            # cover every sliver of it (a missed sliver came within step/√2 of a sample).
            inv.Inflate(edge_clr + step, pcbnew.CORNER_STRATEGY_ROUND_ALL_CORNERS, 16)
            for (x0, y0, x1, y1) in clip_rects(polygon_rects(inv, step), ox, oy, ox + W, oy + H):
                o.add("keepout", all_copper, (lx(x0) + lx(x1)) // 2, (ly(y0) + ly(y1)) // 2,
                      (x1 - x0 + 1) // 2, (y1 - y0 + 1) // 2, "novia")

    dx, dy = o.shift()
    mapping["origin"] = [ox - dx, oy - dy]
    with open(args.out, "w") as f:
        f.write("\n".join(o.lines) + "\n")
    with open(args.out + ".json", "w") as f:
        json.dump(mapping, f, indent=1)
    routed = [n for n in net_names if n not in pours and pad_count[n] >= 2]
    print(f"wrote {args.out}: {len(net_names)} nets ({len(routed)} to route, {len(pours)} poured), "
          f"{nl} layers{' (planes: ' + ', '.join(names[k] for k in sorted(plane_layers)) + ')' if plane_layers else ''}, "
          f"pitch {pitch / NM:.3f} mm, grid {W // pitch + 1}×{H // pitch + 1}")


# ---------------------------------------------------------------- import


def load_map(path):
    with open(path) as f:
        return json.load(f)


def pour_ground(board, name):
    """Fills what is left free on every copper layer with the net `name`, below all zones that are there. Pads
    keep the tracks they have (no spokes, so none can starve); the fill joins those tracks and the vias."""
    net = board.FindNet(name)
    if net is None or net.GetNetCode() <= 0:
        sys.exit(f"no net called {name}")
    for z in board.Zones():
        if not z.GetIsRuleArea():
            z.SetAssignedPriority(z.GetAssignedPriority() + 1)   # same order among themselves
    box = board.GetBoardEdgesBoundingBox()
    zone = pcbnew.ZONE(board)
    layers = pcbnew.LSET()
    for l in copper_layers(board):
        layers.AddLayer(l)
    zone.SetLayerSet(layers)
    zone.SetNet(net)
    outline = zone.Outline()
    outline.NewOutline()
    for x, y in ((box.GetLeft(), box.GetTop()), (box.GetRight(), box.GetTop()), (box.GetRight(), box.GetBottom()), (box.GetLeft(), box.GetBottom())):
        outline.Append(int(x), int(y))
    ds = board.GetDesignSettings()
    zone.SetLocalClearance(int(max(200_000, ds.m_MinClearance)))
    zone.SetMinThickness(int(max(200_000, ds.m_TrackMinWidth)))
    zone.SetPadConnection(pcbnew.ZONE_CONNECTION_NONE)
    zone.SetIslandRemovalMode(pcbnew.ISLAND_REMOVAL_MODE_ALWAYS)
    zone.SetAssignedPriority(0)
    zone.thisown = 0
    board.Add(zone)
    # Drawn openings in the solder mask lay copper bare: no ground there unless they bare ground alone.
    shapes = [g for fp in board.GetFootprints() for g in fp.GraphicalItems()] + list(board.GetDrawings())
    pads = [p for fp in board.GetFootprints() for p in fp.Pads()]
    for mask, copper in ((pcbnew.F_Mask, pcbnew.F_Cu), (pcbnew.B_Mask, pcbnew.B_Cu)):
        for g in shapes:
            if not g.IsOnLayer(mask) or not hasattr(g, "TransformShapeToPolygon"):
                continue
            poly = pcbnew.SHAPE_POLY_SET()
            g.TransformShapeToPolygon(poly, mask, 100_000, 5000, pcbnew.ERROR_OUTSIDE)   # copper at its very edge counts too
            poly.Simplify()
            box = poly.BBox()
            if poly.OutlineCount() == 0 or {p.GetNetname() for p in pads if p.IsOnLayer(copper) and p.GetBoundingBox().Intersects(box)} == {name}:
                continue
            for pts in outlines_of(poly):
                area = pcbnew.ZONE(board)
                area.SetIsRuleArea(True)
                area.SetZoneName("mask opening")
                area.SetDoNotAllowTracks(False)
                area.SetDoNotAllowVias(False)
                area.SetDoNotAllowPads(False)
                area.SetDoNotAllowFootprints(False)
                (getattr(area, "SetDoNotAllowZoneFills", None) or area.SetDoNotAllowCopperPour)(True)
                area.SetLayer(copper)
                area.Outline().NewOutline()
                for x, y in pts:
                    area.Outline().Append(int(x), int(y))
                area.thisown = 0
                board.Add(area)


def import_routes(args):
    mp = load_map(args.map or (args.board_wb + ".json" if args.board_wb else None))
    board = pcbnew.LoadBoard(args.board)
    names = {board.GetLayerName(l): l for l in copper_layers(board)}
    pours = set(mp.get("pours", []))
    keep = mp.get("keep", "pours")
    pad_count = {}
    for fp in board.GetFootprints():
        for p in fp.Pads():
            if p.GetNetCode() > 0:
                pad_count[p.GetNetname()] = pad_count.get(p.GetNetname(), 0) + 1
    # Strip what export stripped.
    removed = 0
    if keep != "all":
        for t in list(board.GetTracks()):
            n = t.GetNetname()
            if keep == "none" or (n not in pours and pad_count.get(n, 0) >= 2):
                board.Delete(t)
                removed += 1
    nets = mp["nets"]
    segs = vias = 0
    for line in open(args.routes):
        w = line.split()
        if not w or w[0] not in ("seg", "via"):
            continue
        net = board.FindNet(nets[w[1]])
        if w[0] == "seg":
            t = pcbnew.PCB_TRACK(board)
            t.SetStart(pcbnew.VECTOR2I(int(w[3]), int(w[4])))
            t.SetEnd(pcbnew.VECTOR2I(int(w[5]), int(w[6])))
            t.SetWidth(int(w[7]))
            t.SetLayer(names[w[2]])
            t.SetNet(net)
            t.thisown = 0  # the board owns it now; else Python frees it under the board
            board.Add(t)
            segs += 1
        else:
            v = pcbnew.PCB_VIA(board)
            v.SetPosition(pcbnew.VECTOR2I(int(w[2]), int(w[3])))
            v.SetViaType(pcbnew.VIATYPE_THROUGH)
            v.SetLayerPair(pcbnew.F_Cu, pcbnew.B_Cu)
            try:
                v.SetWidth(int(w[4]))
            except TypeError:
                v.SetWidth(pcbnew.F_Cu, int(w[4]))
            v.SetDrill(int(w[5]))
            v.SetNet(net)
            v.thisown = 0  # the board owns it now; else Python frees it under the board
            board.Add(v)
            vias += 1
    if args.ground:
        pour_ground(board, args.ground)
    if not args.no_fill:
        board.BuildConnectivity()
        filler = pcbnew.ZONE_FILLER(board)
        filler.Fill(board.Zones())
        print("zones refilled", flush=True)
    board.Save(args.out)
    print(f"wrote {args.out}: removed {removed} old tracks/vias, added {segs} segments and {vias} vias"
          f"{'' if args.no_fill else ', zones refilled'}")
    # pcbnew can crash while Python frees removed items at exit; the file is saved, so leave now.
    sys.stdout.flush()
    os._exit(0)


# ---------------------------------------------------------------- DRC


def drc(args):
    out = args.json or os.path.splitext(args.board)[0] + ".drc.json"
    subprocess.run([kicad.cli(), "pcb", "drc", "--format", "json", "--severity-all", "--units", "mm",
                    "-o", out, args.board], check=False, capture_output=True)
    rep = json.load(open(out))
    kinds = {}
    for v in rep.get("violations", []):
        key = (v.get("severity"), v.get("type"))
        kinds[key] = kinds.get(key, 0) + 1
    print(f"KiCad DRC of {os.path.basename(args.board)}: {len(rep.get('violations', []))} violations, "
          f"{len(rep.get('unconnected_items', []))} unconnected")
    for (sev, typ), n in sorted(kinds.items(), key=lambda kv: -kv[1]):
        print(f"  {n:5d}  {sev:8s} {typ}")
    print(f"(full report: {out})")


# ---------------------------------------------------------------- SPICE

C0 = 299_792_458.0
RHO_CU = 1.72e-8


def microstrip(w, h, t, er):
    """Hammerstad–Jensen microstrip, with Wheeler's thickness correction: (Z0, εeff)."""
    if t > 0 and w > 0:
        w = w + t / math.pi * math.log(4 * math.e / math.sqrt((t / h) ** 2 + (t / (w * math.pi + 1.1 * t * math.pi)) ** 2))
    u = w / h
    a = 1 + math.log((u ** 4 + (u / 52) ** 2) / (u ** 4 + 0.432)) / 49 + math.log(1 + (u / 18.1) ** 3) / 18.7
    b = 0.564 * ((er - 0.9) / (er + 3)) ** 0.053
    eeff = (er + 1) / 2 + (er - 1) / 2 * (1 + 10 / u) ** (-a * b)
    f = 6 + (2 * math.pi - 6) * math.exp(-((30.666 / u) ** 0.7528))
    z0 = 60 / math.sqrt(eeff) * math.log(f / u + math.sqrt(1 + (2 / u) ** 2))
    return z0, eeff


def stripline(w, b, t, er):
    """Symmetric stripline (Cohn/IPC form) between planes `b` apart: (Z0, εeff = εr)."""
    z0 = 60 / math.sqrt(er) * math.log(4 * b / (0.67 * math.pi * (0.8 * w + t)))
    return max(z0, 5.0), er


def read_metrics(path):
    nets, couples, pitch, layers = {}, [], 0, {}
    for line in open(path):
        w = line.split()
        if not w:
            continue
        if w[0] == "pitch":
            pitch = int(w[1])
        elif w[0] == "layer":
            layers[int(w[1])] = w[2]
        elif w[0] == "net":
            d = {"id": w[1], "name": w[2], "class": w[4], "len": int(w[6]), "vias": int(w[8]), "width": int(w[10]),
                 "per_layer": {}, "status": w[-1]}
            for tok in w[11:-2]:
                if tok.startswith("L") and ":" in tok:
                    k, v = tok[1:].split(":")
                    d["per_layer"][int(k)] = int(v)
            nets[w[2]] = d
        elif w[0] == "couple":
            couples.append({"a": w[1], "b": w[2], "layer": int(w[4]), "len": int(w[6]), "gap": int(w[8])})
    return nets, couples, pitch, layers


def layer_models(board_path, names):
    """Per copper layer: (height to nearest plane in m, εr, copper thickness in m, outer?)."""
    copper, diel = stackup(board_path)
    out = {}
    order = names
    for k, name in enumerate(order):
        t = copper.get(name, 0.035) * 1e-3
        if diel:
            if k == 0:
                h, er = diel[0][1], diel[0][2]
            elif k == len(order) - 1:
                h, er = diel[-1][1], diel[-1][2]
            else:
                h = min(diel[k - 1][1], diel[min(k, len(diel) - 1)][1])
                er = diel[k - 1][2]
        else:
            h, er = 0.2, 4.4
        out[k] = (h * 1e-3, er, t, k == 0 or k == len(order) - 1)
    return out


def net_rlc(net, models, freq_skin=None):
    """Total R (Ω), L (H), C (F) of a net's track, from its length per layer."""
    R = L = C = 0.0
    w = net["width"] * 1e-9
    for k, nm in net["per_layer"].items():
        if nm == 0:
            continue
        h, er, t, outer = models[k]
        length = nm * 1e-9
        if outer:
            z0, eeff = microstrip(w, h, t, er)
        else:
            z0, eeff = stripline(w, 2 * h + t, t, er)
        R += RHO_CU * length / (w * t)
        L += z0 * math.sqrt(eeff) / C0 * length
        C += math.sqrt(eeff) / (z0 * C0) * length
    # Vias: about 0.6 nH and 0.3 pF each for a 1.6 mm board (Johnson's estimates).
    L += net["vias"] * 0.6e-9
    C += net["vias"] * 0.3e-12
    return R, L, C


def spice_name(s):
    return re.sub(r"[^A-Za-z0-9_]", "_", s)


def write_lib(metrics, out, board_path, mp):
    nets, couples, pitch, layers = read_metrics(metrics)
    names = mp["layers"]
    models = layer_models(board_path, names)
    lines = [f"* swiftroute parasitics from {metrics}", "* Estimates: closed-form R, L, C per net (3-section ladder),",
             "* via L/C, and coupling between nets that run near each other. Not a field solver.", ""]
    rlc = {}
    for name, n in nets.items():
        if n["len"] == 0 and n["vias"] == 0:
            continue
        R, L, C = net_rlc(n, models)
        rlc[name] = (R, L, C)
        s = spice_name(name)
        lines.append(f".subckt NET_{s} a b")
        lines.append(f"* {name}: {n['len'] / 1e6:.2f} mm, {n['vias']} vias, R {R * 1e3:.2f} mΩ, L {L * 1e9:.2f} nH, C {C * 1e12:.3f} pF")
        nodes = ["a", "n1", "n2", "b"]
        for k in range(3):
            lines.append(f"R{k} {nodes[k]} m{k} {R / 3:.6g}")
            lines.append(f"L{k} m{k} {nodes[k + 1]} {L / 3:.6g}")
            lines.append(f"C{k} {nodes[k + 1]} 0 {C / 3:.6g}")
        lines.append(f"C_in a 0 {C / 6:.6g}")
        lines.append(".ends\n")
    # Coupling: per pair, a mutual capacitance and a coupling coefficient over the shared length.
    lines.append("* Couplings: kc ≈ 1/(1 + (s/h)²) (Johnson & Graham), scaled by shared/total length.")
    pairs = {}
    for c in couples:
        key = (c["a"], c["b"])
        p = pairs.setdefault(key, {"len": 0, "gap": c["gap"], "layer": c["layer"]})
        p["len"] += c["len"]
        p["gap"] = min(p["gap"], c["gap"])
    for (a, b), p in sorted(pairs.items(), key=lambda kv: -kv[1]["len"]):
        if a not in rlc or b not in rlc:
            continue
        h = models[p["layer"]][0]
        s = max(p["gap"] * 1e-9, 1e-5)
        kc = 1 / (1 + (s / h) ** 2)
        frac = min(1.0, p["len"] / max(1, min(nets[a]["len"], nets[b]["len"])))
        k = kc * frac
        cm = kc * (rlc[a][2] + rlc[b][2]) / 2 * frac
        lines.append(f"* COUPLE {a} {b} len {p['len'] / 1e6:.2f} mm gap {s * 1e3:.3f} mm k {k:.4f} Cm {cm * 1e12:.4f} pF")
    with open(out, "w") as f:
        f.write("\n".join(lines) + "\n")
    return nets, pairs, rlc


def spice(args):
    mp = load_map(args.map)
    nets, pairs, rlc = write_lib(args.metrics, args.out, args.board, mp)
    print(f"wrote {args.out}: {len(rlc)} nets, {len(pairs)} coupled pairs")


def spice_eval(args):
    """For each candidate: ngspice step responses through the worst coupled pairs and the longest
    nets, so candidates can be ranked by delay and crosstalk."""
    mp = load_map(args.map)
    rows = []
    for d in args.cands:
        lib = os.path.join(d, "parasitics.lib")
        nets, pairs, rlc = write_lib(os.path.join(d, "metrics.txt"), lib, args.board, mp)
        worst = sorted(pairs.items(), key=lambda kv: -kv[1]["len"])[: args.top]
        longest = sorted((n for n in rlc), key=lambda n: -nets[n]["len"])[: args.top]
        deck = [f"* swiftroute candidate {d}", f".include {os.path.abspath(lib)}", "Vs src 0 PULSE(0 3.3 1n 0.5n 0.5n 20n 40n)"]
        meas = []
        for k, n in enumerate(longest):
            s = spice_name(n)
            deck += [f"Rs{k} src a{k} 33", f"X{k} a{k} b{k} NET_{s}", f"Cl{k} b{k} 0 5p"]
            meas.append(f".meas tran delay_{k} TRIG v(src) VAL=1.65 RISE=1 TARG v(b{k}) VAL=1.65 RISE=1")
            meas.append(f".meas tran over_{k} MAX v(b{k})")
        for k, ((a, b), p) in enumerate(worst):
            sa, sb = spice_name(a), spice_name(b)
            R, L, C = rlc[a]
            h = layer_models(args.board, mp["layers"])[p["layer"]][0]
            s = max(p["gap"] * 1e-9, 1e-5)
            frac = min(1.0, p["len"] / max(1, min(nets[a]["len"], nets[b]["len"])))
            kc = min(0.95, 1 / (1 + (s / h) ** 2) * frac)
            cm = kc * (rlc[a][2] + rlc[b][2]) / 2
            deck += [f"Rxa{k} src xa{k} 33", f"Lxa{k} xa{k} ya{k} {max(rlc[a][1], 1e-12):.6g}", f"Cxa{k} ya{k} 0 {rlc[a][2] + 5e-12:.6g}",
                     f"Rxb{k} 0 xb{k} 33", f"Lxb{k} xb{k} yb{k} {max(rlc[b][1], 1e-12):.6g}", f"Cxb{k} yb{k} 0 {rlc[b][2] + 5e-12:.6g}",
                     f"Kx{k} Lxa{k} Lxb{k} {kc:.4f}", f"Cm{k} ya{k} yb{k} {cm:.6g}"]
            meas.append(f".meas tran xtalk_{k} MAX v(yb{k})")
        deck += [".tran 0.01n 30n", ".control", "run"] + [m.replace(".meas", "meas") for m in meas] + [".endc", ".end"]
        cir = os.path.join(d, "eval.cir")
        open(cir, "w").write("\n".join(deck) + "\n")
        r = subprocess.run(["ngspice", "-b", cir], capture_output=True, text=True)
        vals = dict(re.findall(r"^(\w+)\s*=\s*([-0-9.eE+]+)", r.stdout, re.M))
        delays = [float(vals[f"delay_{k}"]) for k in range(len(longest)) if f"delay_{k}" in vals]
        xt = [float(vals[f"xtalk_{k}"]) for k in range(len(worst)) if f"xtalk_{k}" in vals]
        rows.append((d, max(delays) * 1e9 if delays else float("nan"), max(xt) * 1e3 if xt else 0.0,
                     ", ".join(f"{a}/{b}" for (a, b), _ in worst[:2])))
    print("| candidate | worst delay of the longest nets (ns) | worst crosstalk (mV, 3.3 V step) | worst pairs |")
    print("|---|---|---|---|")
    for d, dl, xt, wp in rows:
        print(f"| {d} | {dl:.3f} | {xt:.1f} | {wp} |")


# ---------------------------------------------------------------- main


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    e = sub.add_parser("export")
    e.add_argument("board")
    e.add_argument("out")
    e.add_argument("--pitch", type=float)
    e.add_argument("--keep", choices=["pours", "all", "none"], default="pours")
    e.add_argument("--route-planes", action="store_true")
    e.add_argument("--plane-only", action="append", default=[], help="with --route-planes: this layer stays a plane (vias only)")
    e.add_argument("--thermal", choices=["pth", "roomy", "all", "none"], default="pth")
    e.add_argument("--guard-pours", choices=["auto", "all", "none"], default="auto")
    e.add_argument("--trust-zones", choices=["all", "planes"], default="all")
    e.add_argument("--mask", choices=["auto", "none"], default="auto", help="keep tracks out of solder-mask openings (auto: unless the project ignores solder-mask bridges)")
    e.add_argument("--neck", type=float, help="narrowest track, in mm, on the last bit into a fine pin (default: the project's minimum width, or 0.127 if it sets none)")
    e.add_argument("--pour", action="append", default=[])
    e.add_argument("--route", action="append", default=[])
    e.add_argument("--priority", action="append", default=[])
    e.add_argument("--noisy", action="append", default=[])
    e.add_argument("--quiet", action="append", default=[])
    e.add_argument("--current", action="append", default=[])
    e.add_argument("--elec", help="the board's electrical spec (docs/ELECTRICAL.md)")
    e.add_argument("--match", action="append", default=[])
    e.add_argument("--pair", action="append", default=[])
    i = sub.add_parser("import")
    i.add_argument("board")
    i.add_argument("routes")
    i.add_argument("out")
    i.add_argument("--map")
    i.add_argument("--board-wb", dest="board_wb")
    i.add_argument("--no-fill", action="store_true")
    i.add_argument("--ground", metavar="NET", help="pour this net over what is left free on every copper layer")
    d = sub.add_parser("drc")
    d.add_argument("board")
    d.add_argument("--json")
    s = sub.add_parser("spice")
    s.add_argument("metrics")
    s.add_argument("out")
    s.add_argument("--board", required=True)
    s.add_argument("--map", required=True)
    v = sub.add_parser("spice-eval")
    v.add_argument("cands", nargs="+")
    v.add_argument("--board", required=True)
    v.add_argument("--map", required=True)
    v.add_argument("--top", type=int, default=3)
    a = ap.parse_args()
    {"export": export, "import": import_routes, "drc": drc, "spice": spice, "spice-eval": spice_eval}[a.cmd](a)


if __name__ == "__main__":
    main()
