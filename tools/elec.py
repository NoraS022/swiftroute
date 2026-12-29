#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright 2026 nora. This file only; the rest of SwiftRoute is under LICENSE.
"""Electrical figures of a routed board, against what its circuit needs.

    elec.py BOARD.kicad_pcb SPEC.json [--json OUT.json] [--all]
    elec.py BOARD.wb SPEC.json --routes ROUTES.wr        the same from swiftroute's files, without KiCad

SPEC says, per net, what current it carries, how fast it switches and how much noise it stands
(docs/ELECTRICAL.md). The figures come from the board's own copper: tracks, vias, pads, filled zones.

  drop      volts lost from the source pads to the worst load pad at the peak current: Kirchhoff's
            equations over the net's tracks, vias and pads (or over its copper on a grid, if poured)
  heat      temperature rise of the hottest millimetre of track at the average (rms) current: IPC-2221
  via       rise of the hottest via barrel, by the same formula, as an inner conductor
  noise     peak volts that the switching nets induce: coupling 1/(1+(D/H)^2) (H. Johnson), D the
            distance and H the height over the nearest ground copper, as mutual capacitance into the
            net's own impedance and as mutual inductance times dI/dt
  L         inductance of the net's copper over its ground, vias included
  bare      length with no ground copper on the next copper layer up or down
  detour    length over the net's shortest spanning tree of pads
These are estimates for comparing layouts of one board, not a field solver's figures. The coupling
formula is an upper bound, and the heating formula leaves out the planes, so both err on the safe side.
"""
import argparse, json, math, re, sys
import numpy as np
from spec import expand, ohms, read, solder_mask

RHO = 1.72e-8            # ohm m, copper at 20 C
MU0 = 4e-7 * math.pi
C0 = 2.998e8
PLATE = 20e-6            # via barrel plating, m
STEP = 0.2               # mm between samples along a track
G = 0.2                  # mm grid for poured nets
RASTER = 0.1             # mm grid for the ground copper
REACH = 4.0              # mm, how far coupling is looked for


# ---- the board

class Board:
    pass


def stackup(path, names):
    """Copper thickness and the dielectric under each copper layer (mm), from the file's stackup."""
    txt = open(path, encoding="utf-8", errors="replace").read()
    a = txt.find("(stackup")
    cu, below, er = [], [], []
    if a >= 0:
        for m in re.finditer(r'\(layer "([^"]+)"\s*\(type "([^"]+)"\)((?:\s*\([^()]*\))*)', txt[a:a + 6000]):
            t = re.search(r"\(thickness ([\d.]+)", m.group(3))
            e = re.search(r"\(epsilon_r ([\d.]+)", m.group(3))
            t = float(t.group(1)) if t else 0.0
            if m.group(2) == "copper":
                cu.append(t); below.append(0.0); er.append(4.4)
            elif cu and m.group(2) in ("prepreg", "core"):
                below[-1] += t
                er[-1] = float(e.group(1)) if e else 4.4
    n = len(names)
    if len(cu) != n:          # none in the file: JLC's 4-layer 1.6 mm board, or an even split
        cu = [0.035] + [0.0175] * (n - 2) + [0.035]
        below = [0.2104, 1.065, 0.2104, 0] if n == 4 else [1.5 / max(1, n - 1)] * (n - 1) + [0]
        er = [4.4] * n
    return cu, below, er


def load(path):
    import pcbnew
    pb = pcbnew.LoadBoard(path)
    b = Board()
    lids = [l for l in pb.GetEnabledLayers().CuStack()]
    b.names = [pb.GetLayerName(l) for l in lids]
    at = {l: k for k, l in enumerate(lids)}
    b.nl = len(lids)
    b.cu, b.below, b.er = stackup(path, b.names)
    b.mask = solder_mask(path)
    b.z = [0.0]
    for k in range(b.nl - 1):
        b.z.append(b.z[-1] + b.below[k] + b.cu[k] / 2 + b.cu[k + 1] / 2)
    mm = lambda v: v / 1e6
    b.segs, b.vias, b.pads, b.fills = [], [], [], []
    for t in pb.GetTracks():
        net = t.GetNetname()
        if t.GetClass() == "PCB_VIA":
            p = t.GetPosition()
            b.vias.append((net, mm(p.x), mm(p.y), mm(t.GetWidth(lids[0])), mm(t.GetDrillValue())))
        else:
            s, e = t.GetStart(), t.GetEnd()
            b.segs.append((net, at[t.GetLayer()], mm(s.x), mm(s.y), mm(e.x), mm(e.y), mm(t.GetWidth())))
    for p in pb.GetPads():
        c = p.GetPosition()
        ls = [at[l] for l in lids if p.IsOnLayer(l)]
        if not ls:
            continue
        poly = p.GetEffectivePolygon(lids[ls[0]])
        o = poly.Outline(0)
        pts = [(mm(o.CPoint(k).x), mm(o.CPoint(k).y)) for k in range(o.PointCount())]
        b.pads.append(dict(net=p.GetNetname(), name=f"{p.GetParentFootprint().GetReference()}.{p.GetNumber()}",
                           x=mm(c.x), y=mm(c.y), layers=ls, pts=pts, drill=mm(p.GetDrillSizeX())))
    if pb.Zones():
        pcbnew.ZONE_FILLER(pb).Fill(pb.Zones())
    for z in pb.Zones():
        if z.GetIsRuleArea():
            continue
        for l in z.GetLayerSet().CuStack():
            if l not in at:
                continue
            ps = z.GetFilledPolysList(l)
            for k in range(ps.OutlineCount()):
                rings = [ps.Outline(k)] + [ps.Hole(k, h) for h in range(ps.HoleCount(k))]
                b.fills.append((z.GetNetname(), at[l], [np.array([(mm(r.CPoint(i).x), mm(r.CPoint(i).y))
                                                                  for i in range(r.PointCount())]) for r in rings]))
    bb = pb.GetBoardEdgesBoundingBox()
    b.x0, b.y0 = mm(bb.GetLeft()) - 0.5, mm(bb.GetTop()) - 0.5
    b.x1, b.y1 = mm(bb.GetRight()) + 0.5, mm(bb.GetBottom()) + 0.5
    return b


def load_light(wb, routes):
    """The same from swiftroute's own files, without KiCad. Ground is taken to fill its zones' layers
    wherever other copper leaves room; other pours come from the board's guard boxes."""
    b = Board(); b.segs, b.vias, b.pads, b.fills, b.masks = [], [], [], [], {}
    mm = lambda v: int(v) / 1e6
    nets, cls, zones, guards, kinds = {}, {}, [], [], []
    b.names = []; cu = gaps = er = None; b.mask = (0.01, 3.3)
    last = None; ox = oy = 0
    for line in open(wb):
        w = line.split()
        if w and w[0] == "#er":
            er = [float(v) for v in w[1:]]
        elif w and w[0] == "#mask":
            b.mask = (mm(w[1]), float(w[2]))
        if not w or w[0][0] == "#":
            continue
        k = w[0]
        if k == "origin":
            ox, oy = mm(w[1]), mm(w[2])
        elif k == "area":
            b.x0, b.y0, b.x1, b.y1 = ox - 0.5, oy - 0.5, ox + mm(w[1]) + mm(w[3]) + 0.5, oy + mm(w[2]) + mm(w[4]) + 0.5
            area = [ox + mm(w[1]), oy + mm(w[2]), ox + mm(w[3]), oy + mm(w[4])]
        elif k == "layer":
            b.names.append(w[1])
        elif k == "class":
            cls[w[1]] = mm(w[5])
        elif k == "net":
            nets[w[1]] = w[2]; kinds.append((w[2], w[3]))
        elif k == "fill":
            zones.append((w[1], w[2]))
        elif k == "copper":
            cu = [mm(v) for v in w[1:]]
        elif k == "gaps":
            gaps = [mm(v) for v in w[1:]]
        elif k in ("pad", "item"):
            net = nets.get(w[1], ""); bits = int(w[2]); x, y, hw, hh, r = (mm(v) for v in w[3:8]); x += ox; y += oy
            ls = [l for l in range(len(b.names)) if bits >> l & 1]
            c = r * 0.29                       # a rounded corner as one cut
            X, Y = hw + r, hh + r
            pts = [(x - X, y - Y + c), (x - X + c, y - Y), (x + X - c, y - Y), (x + X, y - Y + c), (x + X, y + Y - c), (x + X - c, y + Y), (x - X + c, y + Y), (x - X, y + Y - c)]
            last = dict(net=net, name="", x=x, y=y, layers=ls, pts=pts, drill=0.0, clr=mm(w[8]), pad=k == "pad", box=(hw, hh, r))
            if ls:
                b.pads.append(last)
        elif k == "pin" and last:
            last["name"] = w[1]
        elif k == "hole":
            x, y = ox + mm(w[1]), oy + mm(w[2])
            for p in b.pads:
                if abs(p["x"] - x) < 0.01 and abs(p["y"] - y) < 0.01:
                    p["drill"] = 2 * mm(w[3])
        elif k == "guard" and len(w) > 6:
            guards.append((nets[w[6]], int(w[1]), *(mm(v) for v in w[2:6])))
    # Copper kept from before the routing is written as pads without a pin: tracks and vias again.
    kept = [p for p in b.pads if p["pad"] and not p["name"]]
    b.pads = [p for p in b.pads if not (p["pad"] and not p["name"])]
    for p in kept:
        (hw, hh, r), x, y = p["box"], p["x"], p["y"]
        if hw == hh == 0:
            b.vias.append((p["net"], x, y, 2 * r, p["drill"] or r))
            continue
        for l in p["layers"]:
            b.segs.append((p["net"], l, x - hw, y - hh, x + hw, y + hh, 2 * r))
            if hw and hh:                  # a slanted step covers a box: either diagonal may be the track
                b.segs.append((p["net"], l, x - hw, y + hh, x + hw, y - hh, 2 * r))
    n = len(b.names); b.nl = n
    b.cu = cu or [0.035] + [0.0175] * (n - 2) + [0.035]
    b.below = (gaps or ([0.2104, 1.065, 0.2104] if n == 4 else [1.5 / max(1, n - 1)] * (n - 1))) + [0]; b.er = er + er[-1:] if er and len(er) == n - 1 else [4.4] * n
    b.z = [0.0]
    for l in range(n - 1):
        b.z.append(b.z[-1] + b.below[l] + (b.cu[l] + b.cu[l + 1]) / 2)
    for line in open(routes):
        w = line.split()
        if w and w[0] == "seg":
            b.segs.append((nets[w[1]], b.names.index(w[2]), *(int(v) / 1e6 for v in w[3:8])))
        elif w and w[0] == "via":
            b.vias.append((nets[w[1]], *(int(v) / 1e6 for v in w[2:6])))
    box = lambda x, y, hw, hh: [np.array([(x - hw, y - hh), (x + hw, y - hh), (x + hw, y + hh), (x - hw, y + hh)])]
    for net, bits, x, y, hw, hh in guards:
        for l in range(n):
            if bits >> l & 1:
                m = b.masks.setdefault((net, l), grid(b, RASTER)); paint(m, b, RASTER, box(ox + x, oy + y, hw + 1e-3, hh + 1e-3))
    clr = b.clr = dict((n, cls.get(c, 0.15)) for n, c in kinds)
    known = {z[0] for z in zones}
    for net in known - {g[0] for g in guards}:
        for l in range(n):
            if (net, b.names[l]) not in zones:
                continue
            m = grid(b, RASTER); paint(m, b, RASTER, box((area[0] + area[2]) / 2, (area[1] + area[3]) / 2, (area[2] - area[0]) / 2, (area[3] - area[1]) / 2))
            cut = grid(b, RASTER)
            for p in b.pads:
                if p["net"] != net and (l in p["layers"] or p["drill"]):
                    P = np.array(p["pts"]); g = max(p["clr"], clr.get(net, 0.15)); c = P.mean(axis=0)
                    paint(cut, b, RASTER, [c + (P - c) * (1 + g / np.maximum(np.abs(P - c).max(axis=0), 1e-6))])
            for s in b.segs:
                if s[0] != net and s[1] == l:
                    stroke(cut, b, RASTER, *s[2:6], s[6] + 2 * max(clr.get(s[0], 0.15), clr.get(net, 0.15)))
            for v in b.vias:
                if v[0] != net:
                    stroke(cut, b, RASTER, v[1], v[2], v[1], v[2], v[3] + 2 * max(clr.get(v[0], 0.15), clr.get(net, 0.15)))
            for (other, k), q in b.masks.items():
                if k == l:
                    cut |= q
            b.masks[(net, l)] = m & ~cut
    return b


# ---- rasters

def paint(mask, b, g, rings):
    """Fills polygon rings (even-odd) into mask[j, i], whose cell centres are x0 + i g, y0 + j g."""
    ny, nx = mask.shape
    A = np.concatenate([r for r in rings]); B = np.concatenate([np.roll(r, -1, axis=0) for r in rings])
    j0 = max(0, int(math.ceil((A[:, 1].min() - b.y0) / g))); j1 = min(ny - 1, int((A[:, 1].max() - b.y0) / g))
    for j in range(j0, j1 + 1):
        y = b.y0 + j * g + 1e-7
        hit = (A[:, 1] <= y) != (B[:, 1] <= y)
        if not hit.any():
            continue
        a, c = A[hit], B[hit]
        xs = np.sort(a[:, 0] + (y - a[:, 1]) * (c[:, 0] - a[:, 0]) / (c[:, 1] - a[:, 1]))
        for s, e in zip(xs[::2], xs[1::2]):
            i0 = max(0, int(math.ceil((s - b.x0) / g))); i1 = min(nx - 1, int((e - b.x0) / g))
            if i1 >= i0:
                mask[j, i0:i1 + 1] = True


def stroke(mask, b, g, x1, y1, x2, y2, w):
    """Paints a round-ended track; one narrower than a cell still paints the cells along it."""
    ny, nx = mask.shape
    r = max(w / 2, g * 0.71)
    i0, i1 = max(0, int((min(x1, x2) - r - b.x0) / g)), min(nx, int((max(x1, x2) + r - b.x0) / g) + 2)
    j0, j1 = max(0, int((min(y1, y2) - r - b.y0) / g)), min(ny, int((max(y1, y2) + r - b.y0) / g) + 2)
    if i1 <= i0 or j1 <= j0:
        return
    X, Y = np.meshgrid(b.x0 + np.arange(i0, i1) * g, b.y0 + np.arange(j0, j1) * g)
    vx, vy = x2 - x1, y2 - y1
    L = vx * vx + vy * vy
    t = 0 if L == 0 else np.clip(((X - x1) * vx + (Y - y1) * vy) / L, 0, 1)
    mask[j0:j1, i0:i1] |= np.hypot(X - x1 - t * vx, Y - y1 - t * vy) <= r


def grid(b, g):
    return np.zeros((int((b.y1 - b.y0) / g) + 1, int((b.x1 - b.x0) / g) + 1), bool)


def ground_masks(b, gnd):
    out = []
    for l in range(b.nl):
        m = grid(b, RASTER)
        for net, k, rings in b.fills:
            if net == gnd and k == l:
                paint(m, b, RASTER, rings)
        for net, k, x1, y1, x2, y2, w in b.segs:
            if net == gnd and k == l:
                stroke(m, b, RASTER, x1, y1, x2, y2, w)
        if (gnd, l) in getattr(b, "masks", {}):
            m |= b.masks[(gnd, l)]
        out.append(m)
    return out


# ---- direct current

def cg(n, i, j, g, rhs, fixed):
    """Solves the node equations of conductances g between nodes i and j; node `fixed` is at 0 V."""
    diag = np.bincount(i, g, n) + np.bincount(j, g, n)
    diag[diag == 0] = 1.0
    inv = 1 / diag; inv[fixed] = 0
    def mul(v):
        d = g * (v[i] - v[j])
        r = np.bincount(i, d, n) - np.bincount(j, d, n)
        r[fixed] = 0
        return r
    x = np.zeros(n); r = rhs.copy(); r[fixed] = 0
    z = inv * r; p = z.copy(); rz = r @ z; goal = 1e-9 * max(rz, 1e-300)
    for _ in range(20000):
        if rz <= goal:
            break
        q = mul(p); a = rz / (p @ q); x += a * p; r -= a * q
        z = inv * r; s = r @ z; p = z + (s / rz) * p; rz = s
    return x


def via_ohms(drill, h):
    """A barrel h mm long. The plating is outside the finished hole."""
    return RHO * h * 1e-3 / (math.pi * (drill * 1e-3 + PLATE) * PLATE)


def in_pad(p, x, y, slack=0.0):
    pts = p["pts"]; inside = False; near = 1e9
    for k in range(len(pts)):
        (x1, y1), (x2, y2) = pts[k], pts[(k + 1) % len(pts)]
        if (y1 > y) != (y2 > y) and x < x1 + (y - y1) * (x2 - x1) / (y2 - y1):
            inside = not inside
        near = min(near, dist_ps(x, y, x1, y1, x2, y2))
    return inside or near <= slack


def dist_ps(px, py, x1, y1, x2, y2):
    vx, vy = x2 - x1, y2 - y1; L = vx * vx + vy * vy
    t = 0 if L == 0 else max(0, min(1, ((px - x1) * vx + (py - y1) * vy) / L))
    return math.hypot(px - x1 - t * vx, py - y1 - t * vy)


def currents(spec, pads, i):
    """Current into each pad name (positive in), for a total of i amperes."""
    names = [p["name"] for p in pads]
    src = [n for n in spec["from"] if n in names]
    to = spec.get("to") or {n: 1 for n in names if n not in src}
    if isinstance(to, list):
        to = {n: 1 for n in to}
    to = {n: w for n, w in to.items() if n in names}
    if not src or not to:
        return None
    tot = sum(to.values())
    out = {n: i / len(src) for n in src}
    for n, w in to.items():
        out[n] = out.get(n, 0) - i * w / tot
    return out


def track_network(b, net, pads):
    """Nodes and conductors of a net with no pour. Returns (n, conductors, pad node by pad index);
    a conductor is (node, node, ohms, kind, detail)."""
    segs = [s for s in b.segs if s[0] == net]
    vias = [v for v in b.vias if v[0] == net]
    pts = {}                                   # (layer, x, y) in um -> node
    def node(l, x, y):
        return pts.setdefault((l, round(x * 1000), round(y * 1000)), len(pts))
    marks = [[] for _ in range(b.nl)]          # points where a track may be tapped
    for s in segs:
        marks[s[1]] += [(s[2], s[3], s[6] / 2), (s[4], s[5], s[6] / 2)]
    for v in vias:
        for l in range(b.nl):
            marks[l].append((v[1], v[2], v[3] / 2))
    over = []                                  # where a track crosses a pad
    ties = []                                  # copper that touches off its centre line
    cond = []
    for s in segs:
        _, l, x1, y1, x2, y2, w = s
        L = math.hypot(x2 - x1, y2 - y1)
        cuts = {0.0, 1.0}
        if L > 0:
            for (x, y, r) in marks[l]:
                d = dist_ps(x, y, x1, y1, x2, y2)
                if d < max(0.02, w / 2 + r - 0.02 if r else 0):
                    t = min(1, max(0, ((x - x1) * (x2 - x1) + (y - y1) * (y2 - y1)) / L / L))
                    if d >= 0.02 and min(t, 1 - t) * L < w / 2:
                        t = round(t)           # beside an end: join the end itself
                    cuts.add(t)
                    if d > 0.002:
                        ties.append((l, x, y, x1 + t * (x2 - x1), y1 + t * (y2 - y1)))
            for q, p in enumerate(pads):       # a track may cross a pad without ending in it
                if l in p["layers"]:
                    t = min(1, max(0, ((p["x"] - x1) * (x2 - x1) + (p["y"] - y1) * (y2 - y1)) / L / L))
                    if 0 < t < 1 and in_pad(p, x1 + t * (x2 - x1), y1 + t * (y2 - y1), w / 2 - 0.02):
                        cuts.add(t); over.append((q, l, x1 + t * (x2 - x1), y1 + t * (y2 - y1)))
        cuts = sorted(cuts)
        for a, c in zip(cuts, cuts[1:]):
            d = (c - a) * L
            if d < 1e-3:
                continue
            n1 = node(l, x1 + a * (x2 - x1), y1 + a * (y2 - y1)); n2 = node(l, x1 + c * (x2 - x1), y1 + c * (y2 - y1))
            cond.append((n1, n2, RHO * d * 1e-3 / (w * 1e-3 * b.cu[l] * 1e-3), "track", (l, d, w)))
    for v in vias:
        for l in range(b.nl - 1):
            h = b.z[l + 1] - b.z[l]
            cond.append((node(l, v[1], v[2]), node(l + 1, v[1], v[2]), via_ohms(v[4], h), "via", (v[1], v[2], v[4])))
    for l, x, y, tx, ty in ties:
        cond.append((node(l, x, y), node(l, tx, ty), 1e-5, "pad", None))
    # A pad is one node: whatever ends inside it is joined to it.
    pad_node = []
    over = [(q, node(l, x, y)) for q, l, x, y in over]
    keys = list(pts.items())
    n = len(pts)
    for p in pads:
        pn = n; n += 1
        pad_node.append(pn)
        for (l, x, y), k in keys:
            if l in p["layers"] and abs(x / 1000 - p["x"]) < 12 and abs(y / 1000 - p["y"]) < 12 and in_pad(p, x / 1000, y / 1000, 0.05):
                cond.append((pn, k, 1e-6, "pad", None))
    for q, k in over:
        cond.append((pad_node[q], k, 1e-6, "pad", None))
    return n, cond, pad_node


def joined(n, I, J):
    """The lowest node each node hangs together with."""
    lab = np.arange(n)
    while True:
        old = lab.copy()
        lo = np.minimum(lab[I], lab[J]); np.minimum.at(lab, I, lo); np.minimum.at(lab, J, lo)
        lab = lab[lab]
        if (lab == old).all():
            return lab


def whole(b, net, pads):
    """Whether a net's tracks join all its pads. Same-named pads (a part's doubled pins) count as one."""
    n, cond, pad_node = track_network(b, net, pads)
    if not cond:
        return False
    names = {}
    cond = [(c[0], c[1]) for c in cond]
    for p, k in zip(pads, pad_node):
        if p["name"] in names:
            cond.append((k, names[p["name"]]))
        names[p["name"]] = k
    lab = joined(n, np.array([c[0] for c in cond]), np.array([c[1] for c in cond]))
    return len({lab[k] for k in pad_node}) == 1


def poured_network(b, net, pads):
    ms = []
    for l in range(b.nl):
        m = grid(b, G)
        for nn, k, rings in b.fills:
            if nn == net and k == l:
                paint(m, b, G, rings)
        q = getattr(b, "masks", {}).get((net, l))
        if q is not None:
            q = q[::2, ::2]; m[:q.shape[0], :q.shape[1]] |= q[:m.shape[0], :m.shape[1]]
        for s in b.segs:
            if s[0] == net and s[1] == l:
                stroke(m, b, G, *s[2:7])
        for p in pads:
            if l in p["layers"]:
                paint(m, b, G, [np.array(p["pts"])])
        ms.append(m)
    ids, n = [], 0
    for m in ms:
        a = -np.ones(m.shape, np.int64); c = m.sum(); a[m] = np.arange(n, n + c); n += int(c); ids.append(a)
    I, J, R = [], [], []
    for l, a in enumerate(ids):
        r = RHO / (b.cu[l] * 1e-3)            # ohms per square
        for p, q in ((a[:, :-1], a[:, 1:]), (a[:-1], a[1:])):
            ok = (p >= 0) & (q >= 0)
            I.append(p[ok]); J.append(q[ok]); R.append(np.full(ok.sum(), r))
    def cell(l, x, y):
        j, i = int(round((y - b.y0) / G)), int(round((x - b.x0) / G))
        return ids[l][j, i] if 0 <= j < ids[l].shape[0] and 0 <= i < ids[l].shape[1] else -1
    ei, ej, er = [], [], []
    holes = [(v[1], v[2], v[4]) for v in b.vias if v[0] == net] + [(p["x"], p["y"], p["drill"]) for p in pads if p["drill"] > 0]
    for x, y, d in holes:
        for l in range(b.nl - 1):
            # Join the ring of cells around the hole, not only its middle.
            for ox, oy in ((0, 0), (d / 2, 0), (-d / 2, 0), (0, d / 2), (0, -d / 2)):
                p, q = cell(l, x + ox, y + oy), cell(l + 1, x + ox, y + oy)
                if p >= 0 and q >= 0:
                    ei.append(p); ej.append(q); er.append(via_ohms(d, b.z[l + 1] - b.z[l]) * 5)
        cells = [cell(l, x, y) for l in range(b.nl)]
        have = [c for c in cells if c >= 0]
        if len(have) == 2 and cells.index(have[1]) - cells.index(have[0]) > 1:
            ei.append(have[0]); ej.append(have[1])
            er.append(via_ohms(d, b.z[cells.index(have[1])] - b.z[cells.index(have[0])]))
    pad_node = []
    for p in pads:
        m = grid(b, G); paint(m, b, G, [np.array(p["pts"])])
        cs = np.concatenate([ids[l][m & (ids[l] >= 0)] for l in p["layers"]])
        pad_node.append(n)
        ei += [n] * len(cs); ej += list(cs); er += [1e-6] * len(cs)
        n += 1
    I = np.concatenate(I + [np.array(ei, np.int64)]); J = np.concatenate(J + [np.array(ej, np.int64)])
    return n, I, J, np.concatenate(R + [np.array(er, float)]), pad_node


def ipc2221_rise(i, area_m2, inner):
    """Temperature rise (K) of a conductor: I = k dT^0.44 A^0.725, A in square mils."""
    a = area_m2 / 6.4516e-10
    return (abs(i) / ((0.024 if inner else 0.048) * a ** 0.725)) ** (1 / 0.44) if a > 0 else 0.0


def is_poured(b, net):
    return any(f[0] == net for f in b.fills) or any(k[0] == net for k in getattr(b, "masks", {}))


def dc(b, net, spec):
    pads = [p for p in b.pads if p["net"] == net and p.get("pad", True)]
    imax = spec.get("max", spec["avg"]); iavg = spec["avg"]
    inj = currents(spec, pads, 1.0)
    if inj is None:
        return {"open": False, "error": "source or load pads not found"}
    poured = is_poured(b, net)
    if poured:
        n, I, J, R, pad_node = poured_network(b, net, pads)
    else:
        n, cond, pad_node = track_network(b, net, pads)
        if not cond:
            return {"open": True}
        I = np.array([c[0] for c in cond]); J = np.array([c[1] for c in cond]); R = np.array([c[2] for c in cond])
    # Pads that share a name (a package's many drain pads) share its current.
    share = {}
    for p in pads:
        share[p["name"]] = share.get(p["name"], 0) + 1
    rhs = np.zeros(n)
    for p, k in zip(pads, pad_node):
        rhs[k] += inj.get(p["name"], 0) / share[p["name"]]
    # Which nodes hang together with the first source?
    root = next(k for p, k in zip(pads, pad_node) if inj.get(p["name"], 0) > 0)
    lab = joined(n, I, J)
    lost = [p["name"] for p, k in zip(pads, pad_node) if inj.get(p["name"], 0) != 0 and lab[k] != lab[root]]
    rhs[lab != lab[root]] = 0
    rhs[root] -= rhs.sum()
    V = cg(n, I, J, 1 / R, rhs, root)
    amps = (V[I] - V[J]) / R
    names = {}
    for p, k in zip(pads, pad_node):
        if inj.get(p["name"], 0) < 0 and lab[k] == lab[root]:
            names[p["name"]] = max(names.get(p["name"], 0), -V[k])
    src = max([-V[k] for p, k in zip(pads, pad_node) if inj.get(p["name"], 0) > 0 and lab[k] == lab[root]] + [0])
    worst = max(names, key=names.get) if names else None
    out = {"open": bool(lost), "lost": lost[:6], "ohms": round(names[worst] + 0 * src, 6) if worst else None,
           "drop_mv": round(names[worst] * imax * 1e3, 2) if worst else None, "worst_pad": worst,
           "loss_mw": round(float((amps ** 2 * R).sum()) * iavg ** 2 * 1e3, 3)}
    if not poured:
        heat, via = 0.0, 0.0
        for a, c in zip(amps, cond):
            if c[3] == "track" and c[4][1] >= 0.0:
                l, d, w = c[4]
                t = ipc2221_rise(a * iavg, w * b.cu[l] * 1e-6, 0 < l < b.nl - 1)
                # Copper spreads the heat of a short neck: weigh pieces under 1 mm by their length.
                heat = max(heat, t * min(1.0, d))
            elif c[3] == "via":
                via = max(via, ipc2221_rise(a * iavg, math.pi * (c[4][2] * 1e-3 + PLATE) * PLATE, True))
        out["heat_k"] = round(heat, 2); out["via_k"] = round(via, 2)
    return out


# ---- fields

def ring_area(rings):
    return sum(0.5 * abs(float((r[:, 0] * np.roll(r[:, 1], -1) - np.roll(r[:, 0], -1) * r[:, 1]).sum())) for r in rings[:1])


def samples(b, net, fills=True):
    """Points along a net's tracks (and its pours' edges): x, y, layer, length each stands for, direction, width."""
    P = []
    for s in b.segs:
        if s[0] != net:
            continue
        L = math.hypot(s[4] - s[2], s[5] - s[3])
        if L == 0:
            continue
        k = max(1, int(round(L / STEP))); t = (np.arange(k) + 0.5) / k
        P.append(np.c_[s[2] + t * (s[4] - s[2]), s[3] + t * (s[5] - s[3]), np.full(k, s[1]), np.full(k, L / k),
                       np.full(k, (s[4] - s[2]) / L), np.full(k, (s[5] - s[3]) / L), np.full(k, s[6]), np.zeros(k)])
    if fills:
        for nn, l, rings in b.fills:
            if nn != net:
                continue
            wide = 2 * ring_area(rings) / max(1e-9, sum(np.hypot(*(np.roll(r, -1, axis=0) - r).T).sum() for r in rings))
            for r in rings:
                q = np.roll(r, -1, axis=0)
                for (x1, y1), (x2, y2) in zip(r, q):
                    L = math.hypot(x2 - x1, y2 - y1)
                    if L < 1e-6:
                        continue
                    k = max(1, int(round(L / STEP))); t = (np.arange(k) + 0.5) / k
                    P.append(np.c_[x1 + t * (x2 - x1), y1 + t * (y2 - y1), np.full(k, l), np.full(k, L / k),
                                   np.full(k, (x2 - x1) / L), np.full(k, (y2 - y1) / L), np.zeros(k), np.full(k, wide)])
    for l in range(b.nl) if fills else []:
        m = getattr(b, "masks", {}).get((net, l))
        if m is None or not m.any():
            continue
        # The cells along a pour's edge, each with the way the edge runs there.
        q = np.pad(m, 1); gx = q[1:-1, 2:].astype(int) - q[1:-1, :-2]; gy = q[2:, 1:-1].astype(int) - q[:-2, 1:-1]
        j, i = np.nonzero(m & ((gx != 0) | (gy != 0))); u, v = -gy[j, i], gx[j, i]; h = np.hypot(u, v)
        k = np.full(len(i), 1.0); wide = 2 * m.sum() * RASTER / max(1, len(i))
        P.append(np.c_[b.x0 + i * RASTER, b.y0 + j * RASTER, k * l, k * RASTER, u / h, v / h, k * 0, k * wide])
    return np.concatenate(P) if P else np.zeros((0, 8))


def ground_distance(m):
    """Distance in mm from each cell to the nearest ground copper on the same layer, up to 4 mm."""
    d = np.where(m, 0.0, 99.0)
    if not m.any() or m.all():
        return d * RASTER
    for _ in range(int(4 / RASTER)):
        old = d
        d = d.copy()
        d[1:] = np.minimum(d[1:], old[:-1] + 1); d[:-1] = np.minimum(d[:-1], old[1:] + 1)
        d[:, 1:] = np.minimum(d[:, 1:], old[:, :-1] + 1); d[:, :-1] = np.minimum(d[:, :-1], old[:, 1:] + 1)
        d[1:, 1:] = np.minimum(d[1:, 1:], old[:-1, :-1] + 1.4142); d[:-1, :-1] = np.minimum(d[:-1, :-1], old[1:, 1:] + 1.4142)
        d[1:, :-1] = np.minimum(d[1:, :-1], old[:-1, 1:] + 1.4142); d[:-1, 1:] = np.minimum(d[:-1, 1:], old[1:, :-1] + 1.4142)
        if (d == old).all():
            break
    return d * RASTER


def ref_height(b, gnd, P):
    """Height over ground at each point: the parallel combination of the nearest ground copper above
    and below. Over a hole in the ground the return current runs along its edge, so the distance to
    the edge counts too: a via's clearance hole hardly matters, a wide slot does. Also whether the
    next copper layer up or down has ground within 0.5 mm of the point."""
    n = len(P)
    if n == 0:
        return np.zeros(0), np.zeros(0, bool)
    i = np.clip(np.rint((P[:, 0] - b.x0) / RASTER).astype(int), 0, gnd[0].shape[1] - 1)
    j = np.clip(np.rint((P[:, 1] - b.y0) / RASTER).astype(int), 0, gnd[0].shape[0] - 1)
    L = P[:, 2].astype(int); z = np.array(b.z)
    if not hasattr(b, "gdist"):
        b.gdist = [ground_distance(m) if m.any() else None for m in gnd]
    far = 1e9
    up, down, near = np.full(n, far), np.full(n, far), np.zeros(n, bool)
    for q in range(b.nl):
        if b.gdist[q] is None:
            continue
        side = b.gdist[q][j, i]
        h = np.where(side < 9, np.hypot(z[q] - z[L], side), far)
        up = np.where(q < L, np.minimum(up, h), up); down = np.where(q > L, np.minimum(down, h), down)
        near |= (np.abs(L - q) == 1) & (side <= 0.5)
    inv = 1 / up + 1 / down
    return np.where(inv > 1e-6, 1 / np.maximum(inv, 1e-9), 2 * b.z[-1]), near


def line(b, w, H, l):
    """Inductance (H/m) and capacitance (F/m) of a track w wide, H over ground."""
    outer = (l == 0) | (l == b.nl - 1)
    er = np.array(b.er)[np.minimum(l, b.nl - 2)]
    t = np.array(b.cu)[l]
    z0 = 87 / np.sqrt(er + 1.41) * np.log(np.maximum(5.98 * H / (0.8 * np.maximum(w, 0.1) + t), 1.25))
    eff = np.where(outer, 0.475 * er + 0.67, er)
    return z0 * np.sqrt(eff) / C0, np.sqrt(eff) / (z0 * C0)


def shielded(b, gnd, V, la):
    """Whether ground copper lies between a victim point and layer la."""
    i = np.clip(np.rint((V[:, 0] - b.x0) / RASTER).astype(int), 0, gnd[0].shape[1] - 1)
    j = np.clip(np.rint((V[:, 1] - b.y0) / RASTER).astype(int), 0, gnd[0].shape[0] - 1)
    out = np.zeros(len(V), bool)
    for q in range(b.nl):
        between = (q > np.minimum(V[:, 2], la)) & (q < np.maximum(V[:, 2], la))
        out |= between & (b.gdist[q][j, i] <= 0.3 if b.gdist[q] is not None else False)
    return out


def coupling(b, gnd, V, H, A, hot=None):
    """Mutual capacitance (F) and inductance (H) between a victim's samples and an aggressor's.
    `hot`: which aggressor samples carry its fast current (all, if None). A pour W wide spreads its
    current, so that only about pi/2 H of its edge acts on a neighbour H over ground."""
    if hot is not None:
        return coupling(b, gnd, V, H, A)[0], coupling(b, gnd, V, H, A[hot])[1]
    cm = lm = 0.0
    if len(V) == 0 or len(A) == 0:
        return 0.0, 0.0
    Lp, Cp = line(b, V[:, 6], H, V[:, 2].astype(int))
    best = np.zeros(len(V)); par = np.zeros(len(V))
    for la in range(b.nl):
        a = A[A[:, 2] == la]
        if len(a) == 0:
            continue
        hid = shielded(b, gnd, V, la)
        for lo in range(0, len(V), 400):
            v = V[lo:lo + 400]
            dx = v[:, None, 0] - a[None, :, 0]; dy = v[:, None, 1] - a[None, :, 1]
            dz = np.array(b.z)[v[:, 2].astype(int)] - b.z[la]
            d2 = dx * dx + dy * dy
            d2 = np.where(d2 < REACH * REACH, d2, 1e9) + (dz * dz)[:, None]
            q = d2.argmin(axis=1); r = np.arange(len(v))
            k = 1 / (1 + d2[r, q] / H[lo:lo + 400] ** 2)
            k = np.where((d2[r, q] > 1e8) | hid[lo:lo + 400], 0, k)
            c = np.abs(v[:, 4] * a[q, 4] + v[:, 5] * a[q, 5])
            c = c * np.minimum(1, math.pi / 2 * H[lo:lo + 400] / np.maximum(a[q, 7], 1e-9))
            better = k > best[lo:lo + 400]
            par[lo:lo + 400] = np.where(better, c, par[lo:lo + 400]); best[lo:lo + 400] = np.maximum(best[lo:lo + 400], k)
    ds = V[:, 3] * 1e-3
    return float((Cp * best * ds).sum()), float((Lp * best * par * ds).sum())


def spike(spec, cm, lm, agg):
    """Peak volts on a victim. Capacitive: a ramp of dv in tr through cm into its impedance and
    capacitance. Inductive: lm dI/dt in series with that impedance, which its capacitance filters."""
    z = spec.get("z", 50.0); c = spec.get("c", 10e-12); tr = agg["tr"]
    v = 0.0
    if cm > 0:
        tau = z * (cm + c)
        v = agg.get("dv", 0) * z * cm / tr * (1 - math.exp(-tr / tau))
    return v + lm * agg.get("di", 0) / tr * (1 - math.exp(-tr / (z * c)))


def via_nh(h_mm, drill_mm):
    h, d = h_mm / 25.4, drill_mm / 25.4
    return 5.08 * h * (math.log(4 * h / d) + 1)


def tree(points):
    """Length of the shortest spanning tree of the points."""
    if len(points) < 2:
        return 0.0
    P = np.array(points); d = np.hypot(P[:, 0] - P[0, 0], P[:, 1] - P[0, 1]); d[0] = 1e18; used = np.zeros(len(P), bool); used[0] = True
    tot = 0.0
    for _ in range(len(P) - 1):
        d[used] = 1e18; k = int(d.argmin()); tot += d[k]; used[k] = True
        d = np.minimum(d, np.hypot(P[:, 0] - P[k, 0], P[:, 1] - P[k, 1]))
    return float(tot)


# ---- the report

OFF = 0.10               # how far from its target an impedance may be: what board houses hold


def references(b):
    """Layers that a plane covers, of whatever net: {layer: its copper}. The return current runs in it."""
    out = {}
    nets = {(n, l) for n, l, _ in b.fills} | set(getattr(b, "masks", {}))
    for net in sorted({n for n, _ in nets}):
        for l, m in enumerate(ground_masks(b, net)):
            j, i = np.nonzero(m) if (net, l) in nets else ((), ())
            if len(i) and (np.ptp(i) + 1) * (np.ptp(j) + 1) >= 0.6 * m.size:
                out[l] = out.get(l, 0) | m
    return out


def beside(b, net, P):
    """From each point of a net's tracks to the edge of other nets' poured copper in the same layer, mm."""
    out = np.full(len(P), 9.0)
    for l in {int(l) for l in P[:, 2]}:
        at = P[:, 2] == l
        for other, k, rings in b.fills:
            if other == net or k != l:
                continue
            for r in rings:
                q = np.roll(r, -1, axis=0); d = q - r; n = np.maximum((d ** 2).sum(axis=1), 1e-12)
                v = P[at, None, :2] - r[None]
                t = np.clip((v * d).sum(axis=2) / n, 0, 1)
                out[at] = np.minimum(out[at], np.hypot(*np.moveaxis(v - t[..., None] * d, 2, 0)).min(axis=1))
        # Pours without KiCad are a raster, too coarse to tell less than the clearance that they keep.
        for (other, k), m in getattr(b, "masks", {}).items():
            if other != net and k == l:
                c = int(1.6 / RASTER); wide = np.pad(m, c); dj, di = np.mgrid[-c:c + 1, -c:c + 1]
                i = np.clip(np.rint((P[at, 0] - b.x0) / RASTER).astype(int), 0, m.shape[1] - 1) + c
                j = np.clip(np.rint((P[at, 1] - b.y0) / RASTER).astype(int), 0, m.shape[0] - 1) + c
                d = np.where(wide[j[:, None, None] + dj, i[:, None, None] + di], np.hypot(di, dj) * RASTER, 9.0).min(axis=(1, 2))
                out[at] = np.minimum(out[at], np.maximum(d, P[at, 6] / 2 + max(b.clr.get(net, 0), b.clr.get(other, 0))))
    return out


def impedance(b, refs, net, target, mate=None):
    """Millimetres of a net's track that are off its impedance by more than OFF, or have no plane beside
    them, and the impedance of the rest by length. Tracks inside the net's own pads don't count."""
    P = samples(b, net, fills=False)
    pads = [p for p in b.pads if p["net"] == net]
    P = P[[not any(l in p["layers"] and in_pad(p, x, y) for p in pads) for x, y, l in P[:, :3]]] if len(P) else P
    if not len(P):
        return 0.0, None
    if not hasattr(b, "rdist"):
        b.rdist = {l: ground_distance(m) for l, m in refs.items()}
    i = np.clip(np.rint((P[:, 0] - b.x0) / RASTER).astype(int), 0, grid(b, RASTER).shape[1] - 1)
    j = np.clip(np.rint((P[:, 1] - b.y0) / RASTER).astype(int), 0, grid(b, RASTER).shape[0] - 1)
    Q = samples(b, mate, fills=False) if mate else P[:0]
    asked, of = {}, []
    for (x, y, l, *_, w, _), a, c, own in zip(P, i, j, beside(b, net, P)):
        l = int(l)
        around = [max([q for q in refs if q < l], default=None), min([q for q in refs if q > l], default=None)]
        if not any(q is not None and b.rdist[q][c, a] <= 0.3 for q in around):
            of.append(None)
            continue
        # Ground poured in the track's own layer, and the partner's edge, in steps of 5 % and up.
        step = lambda v: round(0.01 * 1.05 ** round(math.log(max(v, 0.02) / 0.01, 1.05)), 4)
        own = step(own - w / 2) if own - w / 2 < 1.5 else 0
        gap = 0.0
        R = Q[Q[:, 2] == l] if len(Q) else Q
        if len(R):
            d = np.hypot(R[:, 0] - x, R[:, 1] - y); k = int(d.argmin())
            across = abs((R[k, 0] - x) * R[k, 5] - (R[k, 1] - y) * R[k, 4])     # square to the partner's track
            gap = (across if d[k] < across + STEP else d[k]) - (w + R[k, 6]) / 2
            gap = step(gap) if gap < 3 else 0.0
        q = f"{w:.4g}" + (f"/{gap:.4g}" if gap else "") + f"@L{l}"
        asked.setdefault((l, own), set()).add(q); of.append((l, own, q))
    z = {}
    for (l, own), qs in sorted(asked.items()):
        got = ohms(b.names, b.cu, b.below[:b.nl - 1], b.er[:b.nl - 1], b.mask, set(refs), {l: own} if own else {}, sorted(qs))
        z.update({(l, own, q): v[l][0] * (2 if mate and "/" not in q else 1) for q, v in got.items() if l in v})
    Z = np.array([z.get(k, np.nan) if k else np.nan for k in of])
    off = ~(np.abs(Z / target - 1) <= OFF)
    known = ~np.isnan(Z)
    mean = float((Z[known] * P[known, 3]).sum() / P[known, 3].sum()) if known.any() else None
    return float(P[off, 3].sum()), mean


def analyse(path, spec, routes=None):
    b = load_light(path, routes) if routes else load(path)
    gname = spec.get("ground", "GND")
    names = sorted({p["net"] for p in b.pads if p.get("pad", True)})
    S = expand(spec, names)
    gnd = ground_masks(b, gname)
    lim = {"drop_mv": None, "heat_k": spec.get("heat_k", 10), "via_k": spec.get("via_k", 10)}
    gvias = [(v[1], v[2]) for v in b.vias if v[0] == gname] + [(p["x"], p["y"]) for p in b.pads if p["net"] == gname and p["drill"] > 0]
    cache = {}
    def field(n):
        if n not in cache:
            P = samples(b, n); cache[n] = (P,) + ref_height(b, gnd, P)
        return cache[n]
    aggr = {n: s["switch"] for n, s in S.items() if "switch" in s}
    hot = {}                    # where a poured aggressor's fast current flows: near the pads `at`
    for n, sw in aggr.items():
        if "at" in sw:
            A = field(n)[0]; at = [(p["x"], p["y"]) for p in b.pads if p["net"] == n and p["name"] in sw["at"]]
            hot[n] = np.zeros(len(A), bool)
            for x, y in at:
                hot[n] |= np.hypot(A[:, 0] - x, A[:, 1] - y) < sw.get("reach", 5)
    nets, checks = {}, []
    mates = {n: (p["ohms"], two[1 - k]) for p in spec.get("pairs", []) if p.get("ohms") for two in [p["nets"]] for k, n in enumerate(two)}
    refs = references(b) if mates or any(s.get("ohms") for s in S.values()) else {}
    def check(net, what, value, limit, unit):
        if value is not None and limit:
            checks.append(dict(net=net, what=what, value=round(float(value), 4), limit=limit, unit=unit, ratio=round(float(value) / limit, 3)))
    for n in names:
        if not n or n == gname:
            continue
        pads = [p for p in b.pads if p["net"] == n and p.get("pad", True)]
        if len(pads) < 2:
            continue
        s = S.get(n, {})
        poured = is_poured(b, n)
        segs = [q for q in b.segs if q[0] == n]; vias = [v for v in b.vias if v[0] == n]
        r = dict(length=round(sum(math.hypot(q[4] - q[2], q[5] - q[3]) for q in segs), 2), vias=len(vias),
                 layers={b.names[l]: round(sum(math.hypot(q[4] - q[2], q[5] - q[3]) for q in segs if q[1] == l), 1) for l in sorted({q[1] for q in segs})})
        t = tree([(p["x"], p["y"]) for p in pads]); r["tree"] = round(t, 2)
        r["detour"] = round(r["length"] / t, 2) if t > 0 and segs else None
        P = samples(b, n, fills=False); H, near = ref_height(b, gnd, P)
        if len(P):
            r["bare"] = round(float(P[~near, 3].sum()), 2)
            Lp, _ = line(b, P[:, 6], H, P[:, 2].astype(int))
            r["nh"] = round(float((Lp * P[:, 3]).sum()) * 1e6 + sum(via_nh(b.z[-1], v[4]) for v in vias), 2)
        r["unstitched"] = sum(1 for v in vias if min([math.hypot(v[1] - x, v[2] - y) for x, y in gvias] or [1e9]) > 2.0)
        if "current" in s:
            r["dc"] = dc(b, n, s["current"])
            d = r["dc"]
            if d.get("open") and d.get("drop_mv") is None:
                d["drop_mv"] = 0
            check(n, "drop", d.get("drop_mv"), s["current"].get("drop_mv"), "mV")
            check(n, "heat", d.get("heat_k"), lim["heat_k"], "K"); check(n, "via heat", d.get("via_k"), lim["via_k"], "K")
        if "noise_mv" in s:
            worst = []
            for a, sw in aggr.items():
                if a == n or a in s.get("ignore", []) or n in sw.get("spares", []):
                    continue
                cm, lm = coupling(b, gnd, P, H, field(a)[0], hot.get(a))
                if cm > 0:
                    worst.append((spike(s, cm, lm, sw) * 1e3, a, cm * 1e15, lm * 1e12))
            worst.sort(reverse=True)
            r["noise_mv"] = round(math.sqrt(sum(w[0] ** 2 for w in worst)), 3)
            r["from"] = [dict(net=a, mv=round(v, 3), ff=round(c, 2), ph=round(l, 2)) for v, a, c, l in worst[:3]]
            check(n, "noise", r["noise_mv"], s["noise_mv"], "mV")
        if "nh" in s:
            check(n, "inductance", r.get("nh"), s["nh"], "nH")
        if s.get("fast"):
            check(n, "bare", r.get("bare"), s.get("bare_mm", 10), "mm")
        if (n in mates or s.get("ohms")) and not poured:
            want, mate = mates.get(n, (s.get("ohms"), None))
            off, mean = impedance(b, refs, n, want, mate)
            r["ohms"], r["ohms_off_mm"] = mean and round(mean, 1), round(off, 2)
            check(n, "impedance", off, round(max(2.0, 0.1 * r["length"]), 2), "mm")
        r["whole"] = not r.get("dc", {}).get("open") if poured else whole(b, n, pads)
        if not r["whole"]:
            # A net that isn't there has no noise and no drop: its checks count as failed.
            for c in checks:
                if c["net"] == n:
                    c["ratio"] = max(c["ratio"], 10.0); c["missing"] = True
        nets[n] = r
    for pair in spec.get("pairs", []):
        a, c = nets.get(pair["nets"][0]), nets.get(pair["nets"][1])
        if a and c:
            name = "/".join(pair["nets"])
            if not (a["whole"] and c["whole"]):
                checks.append(dict(net=name, what="mismatch", value=0, limit=pair.get("mismatch_mm", 1), unit="mm", ratio=10.0, missing=True))
                continue
            check(name, "mismatch", abs(a["length"] - c["length"]), pair.get("mismatch_mm"), "mm")
            Pa = samples(b, pair["nets"][0], False); Pc = samples(b, pair["nets"][1], False)
            if len(Pa) and len(Pc):
                gap = np.array([np.hypot(Pc[:, 0] - x, Pc[:, 1] - y).min() for x, y in Pa[:, :2]])
                area = float((gap * Pa[:, 3]).sum()); check(name, "loop area", area, pair.get("area_mm2"), "mm2")
    opens = [n for n, r in nets.items() if not r["whole"]]
    checks.sort(key=lambda c: -c["ratio"])
    by = {}
    for c in checks:
        e = by.setdefault(c["what"], dict(checks=0, over=0, worst=0.0, mean=0.0))
        e["checks"] += 1; e["over"] += c["ratio"] > 1; e["worst"] = max(e["worst"], c["ratio"]); e["mean"] += c["ratio"]
    for e in by.values():
        e["mean"] = round(e["mean"] / e["checks"], 3)
    tot = dict(checks=len(checks), over=sum(c["ratio"] > 1 for c in checks), open=len(opens),
               # Geometric mean of ratio, each check counting from a tenth of its limit up to ten times it.
               stress=round(math.exp(np.mean([math.log(min(10, max(0.1, c["ratio"]))) for c in checks])), 3) if checks else 0,
               loss_mw=round(sum(r["dc"].get("loss_mw") or 0 for r in nets.values() if "dc" in r), 1),
               length_mm=round(sum(r["length"] for r in nets.values()), 1), vias=sum(r["vias"] for r in nets.values()),
               bare_mm=round(sum(r.get("bare", 0) for r in nets.values()), 1),
               unstitched=sum(r["unstitched"] for r in nets.values()),
               detour=round(float(np.mean([r["detour"] for r in nets.values() if r["detour"]])), 3))
    return dict(board=path, total=tot, by=by, open=opens, checks=checks, nets=nets)


def show(R, every=False):
    t = R["total"]
    print(f"{t['checks']} checks, {t['over']} over their limit, {t['open']} nets not joined; stress {t['stress']} "
          f"(1 = every check at its limit)\nlength {t['length_mm']} mm, {t['vias']} vias, detour {t['detour']}, copper loss {t['loss_mw']} mW, "
          f"{t['bare_mm']} mm without ground beside it, {t['unstitched']} vias with no ground via within 2 mm")
    for k, e in sorted(R["by"].items()):
        print(f"  {k:11s} {e['over']:3d} of {e['checks']:3d} over   worst {e['worst']:8.2f} x limit   mean {e['mean']:.2f}")
    for c in R["checks"][:None if every else 25]:
        if c["ratio"] <= 1 and not every:
            break
        extra = "  NOT JOINED" if c.get("missing") else ""
        if c["what"] == "noise" and not extra and R["nets"][c["net"]]["from"]:
            extra = " from " + ", ".join(f"{f['net']} {f['mv']:g}" for f in R["nets"][c["net"]]["from"][:2])
        print(f"  {c['ratio']:7.2f}x {c['net']:14s} {c['what']:10s} {c['value']:g} {c['unit']} (limit {c['limit']:g}){extra}")


if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("board"); ap.add_argument("spec"); ap.add_argument("--json"); ap.add_argument("--routes", help="with a .wb as BOARD: its routes, no KiCad needed"); ap.add_argument("--all", action="store_true")
    a = ap.parse_args()
    R = analyse(a.board, read(a.spec), a.routes)
    if a.json:
        json.dump(R, open(a.json, "w"), indent=1)
    show(R, a.all)
