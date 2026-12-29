#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright 2026 nora. This file only; the rest of SwiftRoute is under LICENSE.
"""Checks elec.py against hand calculations. Needs no KiCad."""
import math
import numpy as np
import elec as E


def board(**k):
    b = E.Board()
    b.names = ["F.Cu", "In1.Cu", "In2.Cu", "B.Cu"]; b.nl = 4
    b.cu = [0.035, 0.0175, 0.0175, 0.035]; b.below = [0.2104, 1.065, 0.2104, 0]; b.er = [4.4, 4.6, 4.4, 4.4]
    b.z = [0.0]
    for i in range(3):
        b.z.append(b.z[-1] + b.below[i] + b.cu[i] / 2 + b.cu[i + 1] / 2)
    b.x0, b.y0, b.x1, b.y1 = 0, 0, 60, 30
    b.segs, b.vias, b.pads, b.fills = [], [], [], []
    b.__dict__.update(k)
    return b


def pad(net, name, x, y, s=0.5, layers=(0,)):
    return dict(net=net, name=name, x=x, y=y, layers=list(layers), drill=0,
                pts=[(x - s, y - s), (x + s, y - s), (x + s, y + s), (x - s, y + s)])


def close(what, got, want, tol):
    ok = abs(got - want) <= tol * abs(want)
    print(f"{'ok  ' if ok else 'FAIL'} {what}: {got:.5g}, by hand {want:.5g}")
    assert ok, what


rect = lambda x1, y1, x2, y2: [np.array([(x1, y1), (x2, y1), (x2, y2), (x1, y2)], float)]
two = [pad("N", "A.1", 5, 10), pad("N", "B.1", 45, 10)]
spec = {"avg": 1, "max": 2, "from": ["A.1"], "to": {"B.1": 1}}

# 1. A straight track, 40 mm by 0.25 mm of 1 oz: the pads short its first and last half millimetre or not.
r = E.dc(board(pads=two, segs=[("N", 0, 5, 10, 45, 10, 0.25)]), "N", spec)
close("track resistance", r["ohms"], 1.72e-8 * 40e-3 / (0.25e-3 * 35e-6), 0.01)
close("its drop at 2 A", r["drop_mv"], 2e3 * r["ohms"], 0.001)
close("its loss at 1 A", r["loss_mw"], 1e3 * r["ohms"], 0.001)
# 2. Two equal tracks side by side halve it.
two_way = [("N", 0, 5, 10, 5, 15, 5), ("N", 0, 5, 15, 45, 15, .25), ("N", 0, 45, 15, 45, 10, 5), ("N", 0, 5, 10, 5, 5, 5), ("N", 0, 5, 5, 45, 5, .25), ("N", 0, 45, 5, 45, 10, 5)]
r2 = E.dc(board(pads=two, segs=two_way), "N", spec)
close("two tracks in parallel", r2["ohms"], r["ohms"] / 2 + 1.72e-8 * 5e-3 / (5e-3 * 35e-6), 0.02)
# 3. A track down to an inner layer and back: half the copper thickness, two vias.
v = [("N", 10, 10, 0.6, 0.3), ("N", 40, 10, 0.6, 0.3)]
r3 = E.dc(board(pads=two, vias=v, segs=[("N", 0, 5, 10, 10, 10, .25), ("N", 2, 10, 10, 40, 10, .25), ("N", 0, 40, 10, 45, 10, .25)]), "N", spec)
h = E.board_h = 0.2104 + 1.065 + 0.035 / 2 + 0.0175 + 0.0175 / 2
hand = 1.72e-8 * (10e-3 / (0.25e-3 * 35e-6) + 30e-3 / (0.25e-3 * 17.5e-6)) + 2 * 1.72e-8 * h * 1e-3 / (math.pi * 0.32e-3 * 20e-6)
close("inner layer and two vias", r3["ohms"], hand, 0.01)
# 4. A poured strip 40 mm by 4 mm, fed over its whole ends.
ends = [dict(pad("N", "A.1", 5, 10), pts=[(4, 8), (5, 8), (5, 12), (4, 12)]), dict(pad("N", "B.1", 45, 10), pts=[(45, 8), (46, 8), (46, 12), (45, 12)])]
r4 = E.dc(board(pads=ends, fills=[("N", 0, rect(4, 8, 46, 12))]), "N", spec)
close("poured strip", r4["ohms"], 1.72e-8 / 35e-6 * 10, 0.05)
# 5. IPC-2221: its worked example, 5 A on an inner layer at 390 square mils, rises 10 K.
close("IPC-2221 example (K)", E.ipc2221_rise(5, 390 * 6.4516e-10, True), 10, 0.02)
# 6. Via inductance: the published test case, 62 mil long, 10 mil hole.
close("via inductance (nH)", E.via_nh(62 * 0.0254, 10 * 0.0254), 1.3262, 0.001)
# 7. Coupling of two parallel tracks over a plane: 1 / (1 + (D/H)^2) of the line's own values.
gnd_fill = [("GND", 1, rect(0, 0, 60, 30))]
def pair(gap, fills=gnd_fill, layer=0):
    b = board(fills=fills, segs=[("V", 0, 5, 10, 25, 10, 0.2), ("A", layer, 5, 10 + gap, 25, 10 + gap, 0.2)])
    g = E.ground_masks(b, "GND"); V = E.samples(b, "V"); H, near = E.ref_height(b, g, V)
    return b, H, near, E.coupling(b, g, V, H, E.samples(b, "A"))
b, H, near, (cm, lm) = pair(0.5)
hh = b.z[1]; L, C = E.line(b, np.array([0.2]), np.array([hh]), np.array([0]))
close("height over ground (mm)", H[0], hh, 0.001); assert near.all()
close("mutual inductance (nH)", lm * 1e9, L[0] * 20e-3 / (1 + (0.5 / hh) ** 2) * 1e9, 0.01)
close("track inductance (nH/mm)", L[0] * 1e6, 0.2 * math.log(8 * hh / 0.2 + 0.2 / (4 * hh)), 0.15)      # Wheeler, a flat strip over a plane
close("falls with distance squared", pair(0.5)[3][1] / pair(2.0)[3][1], (1 + (2 / hh) ** 2) / (1 + (0.5 / hh) ** 2), 0.01)
# 8. Ground between two layers hides them from each other; without ground they couple more.
assert pair(0.5, layer=2)[3] == (0.0, 0.0); print("ok   a plane between two tracks shields them")
assert pair(0.5, fills=[])[3][1] > 2 * lm; assert not pair(0.5, fills=[])[2].any(); print("ok   no ground: more coupling, and counted as bare")
# A via's clearance hole hardly changes the height over ground; a wide slot does.
def over(hole):
    b = board(fills=[("GND", 1, rect(0, 0, 60, 30))], segs=[("V", 0, 5, 10, 25, 10, 0.2)]); g = E.ground_masks(b, "GND")
    i, j = int((15 - b.x0) / E.RASTER), int((10 - b.y0) / E.RASTER); r = int(hole / 2 / E.RASTER); g[1][j - r:j + r + 1, i - r:i + r + 1] = False
    return E.ref_height(b, g, np.array([[15, 10, 0, .2, 1, 0, .2, 0]]))
close("height over a 0.8 mm hole", over(0.8)[0][0], math.hypot(hh, 0.45), 0.1); assert over(0.8)[1].all()
close("height over a 6 mm slot", over(6)[0][0], math.hypot(hh, 3.05), 0.05); assert not over(6)[1].any()
# 9. A ramp into a high impedance: the capacitive divider; into a low one: z C dV/dt.
s = {"tr": 10e-9, "dv": 10}
close("spike, high impedance", E.spike({"z": 1e9, "c": 9e-12}, 1e-12, 0, s), 1.0, 0.01)
close("spike, low impedance", E.spike({"z": 50, "c": 1e-13}, 1e-14, 0, s), 50 * 1e-14 * 10 / 10e-9, 0.01)
close("shortest tree", E.tree([(0, 0), (3, 0), (3, 4)]), 7, 1e-9)
# 10. swiftroute's own files: copper kept from before the routing (pads without a pin) is track and via again.
import os, tempfile
with tempfile.TemporaryDirectory() as d:
    um = lambda *v: " ".join(str(int(x * 1e6)) for x in v)
    V = (1 << 29) | (1 << 30) | 15
    open(os.path.join(d, "b.wb"), "w").write("\n".join([
        "swiftroute-board 1", "origin 0 0", f"area {um(0, 0, 30, 20)}", "layer F.Cu h", "layer In1.Cu v", "layer In2.Cu h", "layer B.Cu v",
        f"class D width {um(.2)} clearance {um(.1)} via {um(.6, .3)}", "net 1 V D",
        f"pad 1 1 {um(5, 10, .3, .3, 0, .1)} 1", "pin A.1", f"pad 1 1 {um(25, 10, .3, .3, 0, .1)} 2", "pin B.1",
        f"pad 1 {V} {um(10, 10, 0, 0, .3, .1)} 3", f"hole {um(10, 10, .15)}",
        f"pad 1 8 {um(15, 10, 5, 0, .1, .1)} 3", f"pad 1 {V} {um(20, 10, 0, 0, .3, .1)} 3", f"hole {um(20, 10, .15)}"]))
    seg = lambda x1, x2: f"seg 1 F.Cu {um(x1, 10, x2, 10, .2)}"
    open(os.path.join(d, "r.wr"), "w").write("\n".join(["swiftroute-routes 1", seg(5, 10), seg(20, 25)]))
    open(os.path.join(d, "cut.wr"), "w").write("\n".join(["swiftroute-routes 1", seg(5, 10)]))
    spec = {"nets": {"V": {"current": {"avg": 1, "max": 1, "from": ["A.1"], "to": {"B.1": 1}, "drop_mv": 100}}}}
    R = E.analyse(os.path.join(d, "b.wb"), spec, os.path.join(d, "r.wr")); v = R["nets"]["V"]
    assert R["open"] == [] and v["vias"] == 2, "kept copper joins the net"
    close("length with kept copper", v["length"], 20, 1e-6)
    barrel = E.RHO * E.load_light(os.path.join(d, "b.wb"), os.path.join(d, "r.wr")).z[-1] * 1e-3 / (math.pi * (0.3e-3 + E.PLATE) * E.PLATE)
    close("drop over kept copper", v["dc"]["drop_mv"], 1e3 * (E.RHO * 20e-3 / (0.2e-3 * 35e-6) + 2 * barrel), 0.05)
    assert E.analyse(os.path.join(d, "b.wb"), spec, os.path.join(d, "cut.wr"))["open"] == ["V"], "a real gap still shows"
# 11. Impedance, by swiftroute's field solver: Hammerstad and Jensen give 66.5 ohm for 0.2 mm of this board
# without a mask, whichever net the plane is of. Half a track off its plane counts as off, and so does no plane.
def track(fills, target=66.1, w=0.2, mate=None, net="V"):
    b = board(fills=fills, mask=(0, 1), pads=[pad("V", "A.1", 5, 10), pad("V", "B.1", 25, 10)],
              segs=[("V", 0, 5, 10, 25, 10, w)] + ([("W", 0, 5, 10 + mate, 25, 10 + mate, w)] if mate else []))
    return E.impedance(b, E.references(b), net, target, "W" if mate else None)
u = 0.2 / 0.2104
off, z = track(gnd_fill)
close("impedance of a track", z, 66.5, 0.03); assert off == 0
assert track([("VDD", 1, rect(0, 0, 60, 30))])[1] == z and track(gnd_fill, w=0.6)[0] > 18
close("track without a plane (mm)", track([])[0], 19, 0.03); assert track([])[1] is None
close("off the plane's edge (mm)", track([("GND", 1, rect(0, 0, 60, 30)[:1] + [rect(15, 5, 40, 15)[0]])])[0], 9.5, 0.08)
close("far apart, a pair is two tracks", track(gnd_fill, mate=4.0)[1], 2 * z, 0.01)
assert track(gnd_fill, mate=0.35)[1] < 1.8 * z; print("ok   close together, a pair has less than twice")
print("all checks passed")
