#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""bridge_test.py [BOARD.kicad_pcb ...]   does the bridge put every pad's copper where it is?

Compares the pieces that `kicad_bridge.py export` writes with KiCad's own polygon of each pad: the pieces
must cover all of the copper, and every piece that a track may land on must lie on it. Without arguments it
draws a board of awkward pads: off-centre, turned, notched, trapezoid, chamfered. Needs KiCad's Python module."""
import gc, importlib.util, json, math, os, random, sys, tempfile

import pcbnew

gc.disable()
HERE = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("kicad_bridge", os.path.join(HERE, "..", "bridge", "kicad_bridge.py"))
bridge = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bridge)
MM = 1_000_000


def awkward():
    board = pcbnew.BOARD()
    fp = pcbnew.FOOTPRINT(board)
    fp.SetReference("T1")
    board.Add(fp)
    v = lambda x, y: pcbnew.VECTOR2I(int(x * MM), int(y * MM))
    n = 0
    for shape in ("circle", "oval", "rect", "roundrect", "trapezoid", "chamfered", "notched"):
        for turn in (0, 30, 45, 90, 135, 180, 270):
            for off in ((0, 0), (0.9, 0), (-0.3, 0.2)):
                p = pcbnew.PAD(fp)
                p.SetNumber(str(n + 1))
                p.SetAttribute(pcbnew.PAD_ATTRIB_SMD)
                p.SetLayerSet(pcbnew.PAD.SMDMask())
                p.SetSize(pcbnew.F_Cu, v(1.0, 1.0) if shape == "circle" else v(0.875, 0.2) if n % 2 else v(1.7, 1.1))
                p.SetShape(pcbnew.F_Cu, dict(circle=pcbnew.PAD_SHAPE_CIRCLE, oval=pcbnew.PAD_SHAPE_OVAL, rect=pcbnew.PAD_SHAPE_RECTANGLE, roundrect=pcbnew.PAD_SHAPE_ROUNDRECT,
                                             trapezoid=pcbnew.PAD_SHAPE_TRAPEZOID, chamfered=pcbnew.PAD_SHAPE_CHAMFERED_RECT, notched=pcbnew.PAD_SHAPE_CUSTOM)[shape])
                if shape == "roundrect":
                    p.SetRoundRectRadiusRatio(pcbnew.F_Cu, 0.25)
                if shape == "trapezoid":
                    p.SetDelta(pcbnew.F_Cu, v(0, 0.15))
                if shape == "chamfered":
                    p.SetChamferRectRatio(pcbnew.F_Cu, 0.2)
                    p.SetChamferPositions(pcbnew.F_Cu, 1)
                if shape == "notched":
                    p.SetSize(pcbnew.F_Cu, v(0.3, 0.3))
                    poly = pcbnew.VECTOR_VECTOR2I()
                    for x, y in ((-0.65, -0.75), (0.5, -0.75), (0.5, 0.75), (-0.65, 0.75), (-0.15, 0)):
                        poly.append(v(x, y))
                    p.AddPrimitivePoly(pcbnew.F_Cu, poly, 0, True)
                p.SetOffset(pcbnew.F_Cu, v(*off) if shape != "notched" else v(0, 0))
                p.SetOrientationDegrees(turn)
                p.SetPosition(v(10 + 4 * (n % 14), 10 + 4 * (n // 14)))
                fp.Add(p)
                n += 1
    return board


def ties():
    """The pads of a small net tie touch. Each must keep its half of the bridge and offer its far end."""
    board = pcbnew.BOARD()
    fp = pcbnew.FOOTPRINT(board)
    board.Add(fp)
    v = lambda x, y: pcbnew.VECTOR2I(int(x * MM), int(y * MM))
    pads = []
    for k, x in enumerate((10.0, 10.25)):
        net = pcbnew.NETINFO_ITEM(board, f"N{k}")
        board.Add(net)
        p = pcbnew.PAD(fp)
        p.SetAttribute(pcbnew.PAD_ATTRIB_SMD)
        p.SetLayerSet(pcbnew.PAD.SMDMask())
        p.SetShape(pcbnew.F_Cu, pcbnew.PAD_SHAPE_RECTANGLE)
        p.SetSize(pcbnew.F_Cu, v(0.25, 0.25))
        p.SetPosition(v(x, 10))
        p.SetNet(net)
        fp.Add(p)
        pads.append(p)
    a, b = pads
    box = lambda p: (p.GetPosition().x, p.GetPosition().y, 125_000, 125_000, 0)
    x = 10 * MM
    split = bridge.tie_split((x, x - 130_000, x + 250_000, x + 130_000), pads)
    ok = split == [(x, x - 130_000, x + 125_000, x + 130_000), (x + 125_000, x - 130_000, x + 250_000, x + 130_000)]
    ok &= bridge.tie_split((x, x - 10_000, x + 50_000, x + 10_000), pads) == [(x, x - 10_000, x + 50_000, x + 10_000)]
    left, right = bridge.tie_end(a, box(a), pads, 225_000), bridge.tie_end(b, box(b), pads, 225_000)
    # 0.225 mm from the other pad, and inside its own.
    ok &= left == (x - 100_000, x, 25_000, 125_000, 0) and right == (x + 350_000, x, 25_000, 125_000, 0)
    ok &= bridge.tie_end(a, (x, x, 0, 0, 125_000), pads, 225_000) == (x - 100_000, x, 0, 0, 25_000)
    return ok and bridge.tie_end(a, box(a), pads, 100_000) is None


def faults(pad, layer, rng):
    land, cover = bridge.pad_pieces(pad, layer)
    cover = cover or land
    poly = bridge.pad_polygon(pad, layer)
    bb = poly.BBox()
    inside = lambda i, x, y, more: math.hypot(max(0, abs(x - i[0]) - i[2]), max(0, abs(y - i[1]) - i[3])) <= i[4] + more
    bad = []
    for _ in range(400):
        x, y = rng.randint(bb.GetLeft(), bb.GetRight()), rng.randint(bb.GetTop(), bb.GetBottom())
        here = poly.Contains(pcbnew.VECTOR2I(x, y))
        # The polygon of a round shape lies up to 2 um outside it.
        if here and not any(inside(i, x, y, 2500) for i in cover):
            bad.append(f"copper at ({x / MM:.4f}, {y / MM:.4f}) is not covered")
    for i in land:
        for _ in range(4):
            a = rng.random() * 2 * math.pi
            x, y = i[0] + rng.choice((-1, 1)) * i[2] + i[4] * math.cos(a), i[1] + rng.choice((-1, 1)) * i[3] + i[4] * math.sin(a)
            x, y = i[0] + (x - i[0]) * 0.999, i[1] + (y - i[1]) * 0.999
            if not poly.Contains(pcbnew.VECTOR2I(int(x), int(y)), -1, 3000):
                bad.append(f"a track may land at ({x / MM:.4f}, {y / MM:.4f}), off the copper")
    # One pad is one piece of copper.
    seen, todo = {0}, [0]
    while todo:
        a = land[todo.pop()]
        for k, b in enumerate(land):
            if k not in seen and math.hypot(max(0, abs(a[0] - b[0]) - a[2] - b[2]), max(0, abs(a[1] - b[1]) - a[3] - b[3])) <= a[4] + b[4]:
                seen.add(k)
                todo.append(k)
    if len(seen) != len(land):
        bad.append(f"{len(land) - len(seen)} of {len(land)} pieces hang loose")
    return bad


def corner():
    """Copper off the board's edge moves the file's corner, and nothing else."""
    o = bridge.Out()
    for line in ("origin 5000000 7000000", "area 300000 300000 9000000 9000000", "grid 350000 350000", "hole_clearance 250000", "item 0 1 -1500000 20 30 40 5 100000", "hole 60 70 80"):
        o.add(*line.split())
    moved = o.shift()
    want = ["origin 3000000 7000000", "area 2300000 300000 11000000 9000000", "grid 2350000 350000", "hole_clearance 250000", "item 0 1 500000 20 30 40 5 100000", "hole 2000060 70 80"]
    return moved == (2_000_000, 0) and o.lines == want


def areas(rng):
    """The boxes that stand for an area hold every one of the nine points per box that KiCad finds in it, and
    no box is without one."""
    for _ in range(40):
        poly = pcbnew.SHAPE_POLY_SET()
        poly.NewOutline()
        n = rng.randint(3, 9)
        for k in range(n):
            a, r = (k + rng.random() * 0.8) * 2 * math.pi / n, rng.randint(400_000, 5_000_000)
            poly.Append(int(r * math.cos(a)) + 6_000_000, int(r * math.sin(a)) + 6_000_000)
        bb, step = poly.BBox(), rng.choice((100_000, 130_001))
        x0, y0, x1, y1 = bb.GetX(), bb.GetY(), bb.GetRight(), bb.GetBottom()
        boxes = bridge.polygon_rects(poly, step)
        if len(boxes) == 1:
            continue
        for x in range(x0, x1, step):
            for y in range(y0, y1, step):
                xb, yb = min(x + step, x1), min(y + step, y1)
                here = [poly.Contains(pcbnew.VECTOR2I(int(u), int(v)), -1, e) for e in (0, 2) for u in (x, (x + xb) / 2, xb) for v in (y, (y + yb) / 2, yb)]
                box = any(a <= x and xb <= c and b <= y and yb <= d for a, b, c, d in boxes)
                if box and not any(here) or not box and any(poly.Contains(pcbnew.VECTOR2I(int(u), int(v))) and not poly.CollideEdge(pcbnew.VECTOR2I(int(u), int(v)), None, 2) for u in (x, (x + xb) / 2, xb) for v in (y, (y + yb) / 2, yb)):
                    return False
    return True


def rules():
    """Sizes that a net class leaves out, the board's minimums, and custom rules about whole classes."""
    with tempfile.TemporaryDirectory() as d:
        f = os.path.join(d, "b.kicad_pcb")
        json.dump({"net_settings": {"classes": [{"name": "Default", "track_width": 0.18, "clearance": 0.1, "via_diameter": 0.5, "via_drill": 0.3}, {"name": "A"}, {"name": "B", "clearance": 0.3}]},
                   "board": {"design_settings": {"rules": {"min_clearance": 0.11, "min_via_annular_width": 0.15}}}}, open(os.path.join(d, "b.kicad_pro"), "w"))
        open(os.path.join(d, "b.kicad_dru"), "w").write("""(version 1)
# a comment
(rule "thin inside" (layer inner) (condition "A.NetClass == 'A'") (constraint track_width (min 0.1mm) (max 0.12mm)))
(rule wide (condition "A.NetClass == 'B'") (constraint clearance (min 20mil)))
(rule "near U1" (condition "A.memberOfFootprint('U1')") (constraint clearance (min 0.1mm)))
(rule holes (layer outer) (condition "A.Net != B.Net") (constraint hole_to_hole (min 0.5mm)))
(rule "holes of one net" (condition "A.Net == B.Net") (constraint hole_to_hole (min 0.25mm)))""")
        c = bridge.project_classes(f)[0]
        got = [(c[n].GetTrackWidth(), c[n].GetClearance(), c[n].GetViaDiameter()) for n in "AB"]
        return got == [(180_000, 110_000, 600_000), (180_000, 300_000, 600_000)] and bridge.custom_rules(f, ["F.Cu", "In1.Cu", "B.Cu"], list(c)) == (
            {"A": {1: (100_000, 120_000, None)}}, {"B": 508_000}, ["near U1"], 500_000)


def main():
    boards = [(f, pcbnew.LoadBoard(f)) for f in sys.argv[1:]] or [("awkward pads", awkward())]
    rng, wrong = random.Random(1), 0
    for name, board in boards:
        pads = most = 0
        for p in board.GetPads():
            for layer in p.GetLayerSet().CuStack():
                if not board.IsLayerEnabled(layer) or not p.IsOnLayer(layer):
                    continue
                pads += 1
                most = max(most, len(bridge.pad_pieces(p, layer)[0]))
                bad = faults(p, layer, rng)
                if bad:
                    wrong += 1
                    if wrong <= 10:
                        print(f"  {name} {p.GetParentFootprint().GetReference()}.{p.GetNumber()} turned {p.GetOrientationDegrees():g}: {bad[0]} ({len(bad)} faults)")
        print(f"{name}: {pads} pad shapes, at most {most} pieces each")
    if not ties():
        wrong += 1
        print("a net tie's pads are split wrongly")
    if not corner():
        wrong += 1
        print("copper off the board's edge is moved wrongly")
    if not areas(rng):
        wrong += 1
        print("an area's boxes don't match it")
    if not rules():
        wrong += 1
        print("net classes or custom rules are read wrongly")
    print("FAIL" if wrong else "ok")
    sys.stdout.flush()
    os._exit(1 if wrong else 0)


main()
