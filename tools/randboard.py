#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright 2026 nora. This file only; the rest of SwiftRoute is under LICENSE.
"""Random but plausible boards, with their electrical specs, to test routing on more than one design.

    randboard.py KIND SEED OUTDIR      writes OUTDIR/board.kicad_pcb, .kicad_pro and board.elec.json

KIND  motor   1-3 half bridges with shunts and current amplifiers, gate driver, buck, MCU
      sensor  4-8 high-impedance analog inputs, amplifiers, buck, relay drivers, SPI, MCU
      power   2-4 bucks or LDO rails feeding loads of 0.3-3 A, load switches, MCU
The seed picks the parts' sizes, the currents, how sensitive each input is, and the placement. Four
copper layers: signals on F.Cu, In2.Cu and B.Cu, ground planes on In1.Cu and (cut by tracks) B.Cu.
"""
import json, math, os, random, re, sys
import pcbnew

MM = pcbnew.FromMM
V = lambda x, y: pcbnew.VECTOR2I(MM(x), MM(y))


# Parts: name -> list of (pad, x, y, w, h, drill), in mm.
def two(d, w, h):
    return [("1", -d / 2, 0, w, h, 0), ("2", d / 2, 0, w, h, 0)]


def dual(n, pitch, span, w, h):
    k = n // 2; o = []
    for i in range(k):
        y = (i - (k - 1) / 2) * pitch
        o.append((str(i + 1), -span / 2, y, w, h, 0)); o.append((str(n - i), span / 2, y, w, h, 0))
    return o


def quad(n, pitch, span, w, h):
    k = n // 4; o = []
    for i in range(k):
        t = (i - (k - 1) / 2) * pitch
        o += [(str(i + 1), -span / 2, t, w, h, 0), (str(k + i + 1), t, span / 2, h, w, 0),
              (str(2 * k + i + 1), span / 2, -t, w, h, 0), (str(3 * k + i + 1), -t, -span / 2, h, w, 0)]
    return o


def header(n, pitch, size, drill):
    return [(str(i + 1), (i - (n - 1) / 2) * pitch, 0, size, size, drill) for i in range(n)]


R0603 = two(1.5, 0.8, 0.95); C0805 = two(1.9, 1.0, 1.45); C1210 = two(2.9, 1.2, 2.7); R2512 = two(5.9, 1.6, 3.2)
SOT23 = [("1", -0.95, 1.1, 0.6, 0.9, 0), ("2", 0.95, 1.1, 0.6, 0.9, 0), ("3", 0, -1.1, 0.6, 0.9, 0)]
SOIC8 = dual(8, 1.27, 5.4, 1.5, 0.6)
FET = [("G", -1.905, 2.8, 0.6, 1.2, 0), ("S", 0.6, 2.8, 3.0, 1.2, 0), ("D", 0, -1.2, 4.4, 4.0, 0)]
XTAL = two(3.6, 1.4, 1.6)
def inductor(d): return two(d, d * 0.32, d * 0.8)


class Design:
    def __init__(s, rng):
        s.r = rng; s.blocks = []; s.sig = []; s.nets = {}; s.pairs = []; s.n = {}

    def ref(s, k):
        s.n[k] = s.n.get(k, 0) + 1
        return f"{k}{s.n[k]}"

    def block(s, edge=False):
        s.blocks.append(dict(parts=[], edge=edge)); return s.blocks[-1]["parts"]

    def add(s, blk, kind, shape, x, y, nets, rot=0):
        r = s.ref(kind); blk.append((r, shape, x, y, rot, nets)); return r

    def spec(s, net, **k):
        t = s.nets.setdefault(net, {})
        for a, b in k.items():
            t[a] = {**t[a], **b} if isinstance(b, dict) and a in t else b

    def rail(s, net, i, frm, drop, peak=2.0):
        s.nets.setdefault(net, {})["current"] = {"avg": round(i, 3), "max": round(i * peak, 3), "from": frm, "to": {}, "drop_mv": round(drop, 1)}

    def load(s, net, pad, w):
        s.loads.setdefault(net, {})[pad] = w

    loads = None


def buck(d, vin, vout, volts_in, volts, iout, name):
    r = d.r; b = d.block(); q = lambda k: f"{name}_{k}"
    u = d.add(b, "U", SOIC8, 0, 0, {"1": q("BST"), "2": vin, "3": q("SW"), "4": "GND", "5": q("FB"), "6": q("COMP"), "7": q("EN"), "8": "GND"})
    ld = r.choice([5.0, 6.5, 8.0]) if iout > 0.8 else 4.0
    l = d.add(b, "L", inductor(ld), -7.5, 1.0, {"2": q("SW"), "1": vout}, 90)
    d.add(b, "C", R0603, -2.6, -4.2, {"1": q("BST"), "2": q("SW")})
    cin = d.add(b, "C", C1210, 2.6, -5.0, {"1": vin, "2": "GND"})
    d.add(b, "C", C0805, -7.5, 7.5, {"1": vout, "2": "GND"}); d.add(b, "C", C0805, -3.5, 7.5, {"1": vout, "2": "GND"})
    d.add(b, "R", R0603, 6.5, 1.2, {"1": vout, "2": q("FB")}, 90); d.add(b, "R", R0603, 6.5, 4.6, {"1": q("FB"), "2": "GND"}, 90)
    d.add(b, "R", R0603, 2.2, 5.2, {"1": q("COMP"), "2": q("CC")}); d.add(b, "C", R0603, 5.0, 7.5, {"1": q("CC"), "2": "GND"})
    d.add(b, "R", R0603, 6.5, -2.2, {"1": vin, "2": q("EN")}, 90)
    tr = r.uniform(5, 15) * 1e-9
    d.spec(q("SW"), switch={"dv": volts_in, "tr": tr, "di": round(iout * 0.6, 2)},
           current={"avg": round(iout * 1.05, 3), "max": round(iout * 1.5, 3), "from": [f"{u}.3"], "to": {f"{l}.2": 1}, "drop_mv": 30})
    d.spec(q("BST"), switch={"dv": volts_in, "tr": tr, "di": 0.3}, nh=15)
    d.spec(q("FB"), z=r.choice([5e3, 1e4, 3e4]), c=1e-11, noise_mv=r.choice([5, 10, 20]), ignore=[q("SW"), q("BST")])
    d.spec(q("COMP"), z=1e4, c=1e-10, noise_mv=30, ignore=[q("SW"), q("BST")])
    d.rail(vout, iout, [f"{l}.1"], volts * r.choice([10, 15, 20]))
    d.load(vin, f"{u}.2", round(iout * volts / volts_in / 0.88, 3))


def mcu(d, rail):
    n = d.r.choice([48, 64]); b = d.block(); span = 8.4 if n == 48 else 11.4
    nets = {}; k = n // 4
    power = [1, k + 1, 2 * k + 1, 3 * k + 1]
    for p in power:
        nets[str(p)] = rail; nets[str(p + 1)] = "GND"
    u = d.add(b, "U", quad(n, 0.5, span, 1.4, 0.28), 0, 0, nets)
    e = span / 2 + 2.6
    for (x, y, rot), p in zip(((-e, -span / 4, 90), (-span / 4, e, 0), (e, span / 4, 90), (span / 4, -e, 0)), power):
        d.add(b, "C", R0603, x, y, {"1": rail, "2": "GND"}, rot); d.load(rail, f"{u}.{p}", 0.03)
    nets[str(3)] = "XIN"; nets[str(4)] = "XOUT"
    d.add(b, "Y", XTAL, -e - 3.0, 1.6, {"1": "XIN", "2": "XOUT"}, 90)
    d.add(b, "C", R0603, -e - 6.0, 0, {"1": "XIN", "2": "GND"}, 180); d.add(b, "C", R0603, -e - 6.0, 3.4, {"1": "XOUT", "2": "GND"}, 180)
    for x in ("XIN", "XOUT"):
        d.spec(x, z=400, c=1.2e-11, noise_mv=200, nh=12)
    d.mcu = (nets, [p for p in range(1, n + 1) if str(p) not in nets])


def wire_mcu(d):
    """Gives the signals pins, in runs that belong together, as firmware people do."""
    nets, free = d.mcu; r = d.r
    start = r.randrange(len(free)); free = free[start:] + free[:start]
    for net, p in zip(d.sig, free):
        nets[str(p)] = net
    if len(d.sig) > len(free):
        raise SystemExit("too many signals for the MCU")


DIGITAL = dict(z=50, c=1e-11, noise_mv=400, fast=True, bare_mm=15)


def periph(d, rail, k):
    b = d.block(); q = [f"SPI{k}_{x}" for x in ("SCK", "MISO", "MOSI", "CS")]
    u = d.add(b, "U", SOIC8, 0, 0, {"1": q[3], "2": q[1], "3": rail, "4": "GND", "5": q[2], "6": q[0], "7": rail, "8": rail})
    d.add(b, "C", R0603, 0, -3.8, {"1": rail, "2": "GND"}); d.load(rail, f"{u}.8", 0.02)
    for n in q:
        d.spec(n, **DIGITAL)
    d.sig += q


def comms(d, rail, k):
    b = d.block(True); q = [f"IO{k}_{x}" for x in ("TX", "RX", "A", "B")]
    j = d.add(b, "J", header(6, 2.0, 1.4, 0.8), 0, 0, {"1": rail, "2": q[0], "3": q[1], "4": q[2], "5": q[3], "6": "GND"})
    d.load(rail, f"{j}.1", 0.1)
    for n in q:
        d.spec(n, **DIGITAL)
    d.sig += q


def supply(d, net, volts):
    b = d.block(True)
    j = d.add(b, "J", header(2, 5.08, 3.0, 1.4), 0, 0, {"1": net, "2": "GND"})
    d.add(b, "C", C1210, -2.5, 4.5, {"1": net, "2": "GND"}); d.add(b, "C", C1210, 3.0, 4.5, {"1": net, "2": "GND"})
    d.nets.setdefault(net, {})["current"] = {"from": [f"{j}.1"], "to": {}, "drop_mv": round(volts * 10, 1)}


def switch_load(d, vin, rail, k, amps):
    b = d.block(True); r = d.r
    q = d.add(b, "Q", FET, 0, 0, {"G": f"LG{k}", "S": "GND", "D": f"LD{k}"})
    d.add(b, "R", R0603, -4.4, 4.6, {"1": f"LIN{k}", "2": f"LG{k}"}, 90)
    dd = d.add(b, "D", two(4.0, 1.5, 1.7), 5.2, 1.0, {"1": vin, "2": f"LD{k}"}, 90)
    j = d.add(b, "J", header(2, 3.5, 2.2, 1.2), 0, -7.0, {"1": vin, "2": f"LD{k}"})
    dv = r.choice([5, 12, 24]); tr = r.uniform(20, 60) * 1e-9
    d.spec(f"LD{k}", switch={"dv": dv, "tr": tr, "di": amps}, current={"avg": amps, "max": round(amps * 1.6, 2), "from": [f"{j}.2"], "to": {f"{q}.D": 1}, "drop_mv": 60})
    d.load(vin, f"{j}.1", amps); d.sig.append(f"LIN{k}")


def analog(d, rail, k):
    b = d.block(True); r = d.r; a, i, o, f = (f"{x}{k}" for x in ("AIN", "AIP", "AO", "ADC"))
    d.add(b, "J", header(2, 2.54, 1.6, 0.9), 0, -5.5, {"1": a, "2": "GND"})
    d.add(b, "R", R0603, -5.2, -2.0, {"1": a, "2": i}, 90); d.add(b, "C", R0603, -5.2, 2.0, {"1": i, "2": "GND"}, 90)
    u = d.add(b, "U", dual(6, 0.95, 2.6, 1.0, 0.6), 0, 0, {"1": i, "2": "GND", "3": f"INV{k}", "4": o, "5": rail, "6": f"REF"})
    d.add(b, "R", R0603, 0, 3.4, {"1": f"INV{k}", "2": o}); d.add(b, "R", R0603, -3.6, 5.0, {"1": f"INV{k}", "2": "GND"})
    d.add(b, "R", R0603, 4.2, 0.4, {"1": o, "2": f}, 90); d.add(b, "C", R0603, 4.2, 4.2, {"1": f, "2": "GND"}, 90)
    mv = r.choice([1, 2, 5, 10]); z = r.choice([1e3, 1e4, 1e5])
    d.spec(a, z=z, c=2e-11, noise_mv=mv); d.spec(i, z=z, c=r.choice([1e-10, 1e-9]), noise_mv=mv)
    d.spec(f"INV{k}", z=5e3, c=5e-12, noise_mv=mv); d.spec(o, z=50, c=2e-11, noise_mv=mv * 4); d.spec(f, z=200, c=1e-9, noise_mv=r.choice([2, 4]))
    d.load(rail, f"{u}.5", 0.004); d.sig.append(f)


def half_bridge(d, vbus, volts, rail, x, amps):
    b = d.block(True); r = d.r; n = lambda k: f"{k}_{x}"
    qh = d.add(b, "Q", FET, 0, -7.0, {"G": n("GHG"), "S": n("SW"), "D": vbus})
    ql = d.add(b, "Q", FET, 0, 2.2, {"G": n("GLG"), "S": n("LS"), "D": n("SW")})
    d.add(b, "R", R0603, -5.0, -4.2, {"1": n("GH"), "2": n("GHG")}, 0); d.add(b, "R", R0603, -5.0, 5.0, {"1": n("GL"), "2": n("GLG")}, 0)
    rs = d.add(b, "R", R2512, 0, 8.6, {"1": n("LS"), "2": "GND"})
    d.add(b, "C", C1210, 5.4, -8.0, {"1": vbus, "2": "GND"}, 90)
    j = d.add(b, "J", header(1, 1, 3.6, 2.0), 6.2, 1.0, {"1": n("SW")})
    u = d.add(b, "U", dual(6, 0.95, 2.6, 1.0, 0.6), -7.5, 9.6, {"1": n("AMP"), "2": "GND", "3": n("LS"), "4": "GND", "5": "REF", "6": rail})
    d.add(b, "R", R0603, -11.2, 8.6, {"1": n("AMP"), "2": n("IS")}, 180); d.add(b, "C", R0603, -11.2, 11.0, {"1": n("IS"), "2": "GND"}, 180)
    tr = r.uniform(15, 40) * 1e-9; di = round(amps * 1.4, 2)
    sw = {"dv": volts, "tr": tr, "di": di}
    d.spec(n("SW"), switch=sw, current={"avg": amps, "max": round(amps * 2, 2), "from": [f"{qh}.S"], "to": {f"{j}.1": 1}, "drop_mv": 60})
    d.spec(n("LS"), current={"avg": round(amps * 0.7, 2), "max": round(amps * 2, 2), "from": [f"{ql}.S"], "to": {f"{rs}.1": 1}, "drop_mv": 40}, switch={"dv": 0.3, "tr": tr, "di": di})
    for g in ("GH", "GHG"):
        d.spec(n(g), switch={"dv": volts + 10, "tr": tr, "di": 1}, nh=30)
    for g in ("GL", "GLG"):
        d.spec(n(g), switch={"dv": 10, "tr": tr, "di": 1}, nh=30)
    d.spec(n("AMP"), z=50, c=2e-11, noise_mv=20); d.spec(n("IS"), z=200, c=1e-9, noise_mv=r.choice([2, 4, 8]))
    d.load(vbus, f"{qh}.D", amps); d.load(rail, f"{u}.6", 0.003); d.sig.append(n("IS"))


def driver(d, vdrv, rail, xs):
    b = d.block(); nets = {}
    n = 8 * len(xs) + 4 if len(xs) > 1 else 16
    n += n % 2; order = []
    for x in xs:
        order += [f"INH_{x}", f"INL_{x}"]
    left = order + [vdrv, "GND"]
    right = []
    for x in xs:
        right += [f"BST_{x}", f"GH_{x}", f"SW_{x}", f"GL_{x}"]
    n = 2 * max(len(left), len(right))
    for i, t in enumerate(left):
        nets[str(i + 1)] = t
    for i, t in enumerate(right):
        nets[str(n - i)] = t
    u = d.add(b, "U", dual(n, 0.65, 5.8, 1.4, 0.4), 0, 0, nets)
    h = n * 0.65 / 4 + 2.2
    d.add(b, "C", C0805, -3.0, h, {"1": vdrv, "2": "GND"}); d.load(vdrv, f"{u}.{len(left) - 1}", 0.05)
    for i, x in enumerate(xs):
        d.add(b, "C", R0603, 6.2, (i - (len(xs) - 1) / 2) * 2.6, {"1": f"BST_{x}", "2": f"SW_{x}"})
        d.spec(f"BST_{x}", switch={"dv": 24, "tr": 25e-9, "di": 0.5}, nh=20)
        d.spec(f"INH_{x}", **DIGITAL); d.spec(f"INL_{x}", **DIGITAL)
    d.sig += order


def design(kind, rng):
    d = Design(rng); d.loads = {}
    if kind == "motor":
        volts = rng.choice([12, 24, 48]); amps = round(rng.uniform(1.0, 5.0), 1); xs = "ABC"[:rng.choice([2, 3, 3])]
        supply(d, "VBUS", volts); buck(d, "VBUS", "+12V", volts if volts > 12 else 13, 12, rng.uniform(0.2, 0.5), "B1")
        buck(d, "+12V", "+3V3", 12, 3.3, rng.uniform(0.4, 1.0), "B2")
        mcu(d, "+3V3"); driver(d, "+12V", "+3V3", xs)
        for x in xs:
            half_bridge(d, "VBUS", volts, "+3V3", x, amps)
        for k in range(rng.choice([0, 1, 2])):
            analog(d, "+3V3", k + 1)
        periph(d, "+3V3", 1); comms(d, "+3V3", 1)
    elif kind == "sensor":
        supply(d, "VIN", 12); buck(d, "VIN", "+3V3", 12, 3.3, rng.uniform(0.3, 1.2), "B1"); mcu(d, "+3V3")
        for k in range(rng.randint(4, 8)):
            analog(d, "+3V3", k + 1)
        for k in range(rng.randint(1, 3)):
            switch_load(d, "VIN", "+3V3", k + 1, round(rng.uniform(0.5, 2.0), 2))
        periph(d, "+3V3", 1); comms(d, "+3V3", 1)
    elif kind == "power":
        supply(d, "VIN", 24); buck(d, "VIN", "+5V", 24, 5, rng.uniform(1.5, 3.0), "B1"); buck(d, "+5V", "+3V3", 5, 3.3, rng.uniform(0.6, 1.5), "B2")
        if rng.random() < 0.6:
            buck(d, "+5V", "+1V2", 5, 1.2, rng.uniform(0.5, 1.5), "B3")
        mcu(d, "+3V3")
        if "+1V2" in d.nets:
            periph(d, "+1V2", 3)
        for k in range(rng.randint(2, 4)):
            switch_load(d, "+5V", "+3V3", k + 1, round(rng.uniform(0.3, 1.0), 2))
        for k in range(rng.randint(1, 2)):
            analog(d, "+3V3", k + 1)
        for k in range(rng.randint(1, 2)):
            periph(d, "+3V3", k + 1)
        comms(d, "+3V3", 1)
    else:
        raise SystemExit(__doc__)
    if any("REF" in p[5].values() for b in d.blocks for p in b["parts"]):
        b = d.block(); d.add(b, "U", SOT23, 0, 0, {"1": "+3V3", "2": "GND", "3": "REF"}); d.add(b, "C", R0603, 3.6, 0, {"1": "REF", "2": "GND"}, 90)
        d.spec("REF", z=20, c=1e-7, noise_mv=2)
    wire_mcu(d)
    # Rails: add up what they feed. A buck feeds what its loads draw, up to its rating.
    for net, to in d.loads.items():
        c = d.nets.setdefault(net, {}).setdefault("current", {}); c["to"] = to
        tot = round(sum(to.values()), 3)
        if "avg" not in c or tot > c["avg"]:
            c["avg"] = tot
        c["max"] = round(max(c.get("max", 0), c["avg"] * 1.6), 3)
    return d


def turn(x, y, a):
    c, s = [(1, 0), (0, 1), (-1, 0), (0, -1)][int(a // 90) % 4]
    return x * c + y * s, -x * s + y * c


def place(d):
    """Blocks turned at random and packed on shelves; those with connectors go to the outside rows."""
    r = d.r; boxes = []
    for b in d.blocks:
        rot = r.choice([0, 90, 180, 270]); xs, ys = [], []; out = []
        for ref, shape, x, y, a, nets in b["parts"]:
            px, py = turn(x, y, rot); out.append((ref, shape, px, py, (a + rot) % 360, nets))
            for _, sx, sy, w, h, _ in shape:
                qx, qy = turn(sx, sy, (a + rot) % 360); m = max(w, h) / 2 if (a + rot) % 180 else 0
                hw, hh = (h / 2, w / 2) if (a + rot) % 180 else (w / 2, h / 2)
                xs += [px + qx - hw, px + qx + hw]; ys += [py + qy - hh, py + qy + hh]
        boxes.append([out, min(xs), min(ys), max(xs) - min(xs), max(ys) - min(ys), b["edge"]])
    gap = r.uniform(2.0, 3.5)
    width = max(max(b[3] for b in boxes) + 8, math.sqrt(sum((b[3] + gap) * (b[4] + gap) for b in boxes)) * r.uniform(1.0, 1.3))
    r.shuffle(boxes)
    edge = [b for b in boxes if b[5]]; mid = [b for b in boxes if not b[5]]
    order = edge[:len(edge) // 2] + mid + edge[len(edge) // 2:]
    parts = []; x = y = 3.0; row = 0; right = 0
    for out, x0, y0, w, h, _ in order:
        if x + w > width and x > 3.0:
            x = 3.0 + r.uniform(0, 2); y += row + gap; row = 0
        for ref, shape, px, py, a, nets in out:
            parts.append((ref, shape, x + px - x0, y + py - y0, a, nets))
        x += w + gap + r.uniform(0, 1.5); row = max(row, h); right = max(right, x - gap)
    return parts, right + 3, y + row + 3


def write(d, out):
    parts, W, H = place(d); os.makedirs(out, exist_ok=True)
    path = os.path.join(out, "board.kicad_pcb"); b = pcbnew.NewBoard(path)
    b.SetCopperLayerCount(4)
    ds = b.GetDesignSettings(); ds.m_CopperEdgeClearance = MM(0.3); ds.m_HoleToHoleMin = MM(0.25)
    nc = ds.m_NetSettings.GetDefaultNetclass()
    nc.SetTrackWidth(MM(0.2)); nc.SetClearance(MM(0.15)); nc.SetViaDiameter(MM(0.6)); nc.SetViaDrill(MM(0.3))
    nets = {}
    def net(n):
        if n not in nets:
            nets[n] = pcbnew.NETINFO_ITEM(b, n); b.Add(nets[n])
        return nets[n]
    ox, oy = 50.0, 50.0; spare = 0
    for ref, shape, x, y, a, pn in parts:
        f = pcbnew.FOOTPRINT(b); f.SetReference(ref); f.SetValue(ref); f.SetFPID(pcbnew.LIB_ID("rand", ref)); f.SetPosition(V(ox + x, oy + y))
        f.Reference().SetVisible(False); f.Value().SetVisible(False)
        for name, px, py, w, h, drill in shape:
            p = pcbnew.PAD(f); p.SetNumber(name); p.SetSize(V(w, h)); p.SetFPRelativePosition(V(px, py))
            if drill:
                p.SetAttribute(pcbnew.PAD_ATTRIB_PTH); p.SetShape(pcbnew.PAD_SHAPE_CIRCLE); p.SetDrillSize(V(drill, drill)); p.SetLayerSet(pcbnew.PAD.PTHMask())
            else:
                p.SetAttribute(pcbnew.PAD_ATTRIB_SMD); p.SetShape(pcbnew.PAD_SHAPE_RECTANGLE); p.SetLayerSet(pcbnew.PAD.SMDMask())
            if name in pn:
                p.SetNet(net(pn[name]))
            f.Add(p)
        b.Add(f); f.SetOrientationDegrees(a)
    r = pcbnew.PCB_SHAPE(b, pcbnew.SHAPE_T_RECT); r.SetStart(V(ox, oy)); r.SetEnd(V(ox + W, oy + H)); r.SetLayer(pcbnew.Edge_Cuts); r.SetWidth(MM(0.1)); b.Add(r)
    for l in (pcbnew.In1_Cu, pcbnew.B_Cu):
        z = pcbnew.ZONE(b); z.SetLayer(l); z.SetNet(net("GND")); z.SetLocalClearance(MM(0.2)); z.SetMinThickness(MM(0.2))
        z.SetPadConnection(pcbnew.ZONE_CONNECTION_THERMAL); z.SetThermalReliefGap(MM(0.25)); z.SetThermalReliefSpokeWidth(MM(0.3))
        c = pcbnew.SHAPE_LINE_CHAIN()
        for x, y in ((0, 0), (W, 0), (W, H), (0, H)):
            c.Append(V(ox + x, oy + y))
        c.SetClosed(True); z.Outline().AddOutline(c); b.Add(z)
    pcbnew.SaveBoard(path, b)
    have = {n for p in parts for n in p[5].values()}
    spec = {"about": f"random board: {len(parts)} parts, {len(have)} nets, {W:.0f} x {H:.0f} mm", "ground": "GND", "heat_k": 10, "via_k": 10,
            "nets": {re.escape(n): s for n, s in sorted(d.nets.items()) if n in have}, "pairs": []}
    json.dump(spec, open(os.path.join(out, "board.elec.json"), "w"), indent=1)
    print(spec["about"])


if __name__ == "__main__":
    if len(sys.argv) != 4:
        raise SystemExit(__doc__)
    write(design(sys.argv[1], random.Random(f"{sys.argv[1]}-{sys.argv[2]}")), sys.argv[3])
