# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright 2026 nora. This file only; the rest of SwiftRoute is under LICENSE.
"""Reads what a board's circuit needs (docs/EXTRA.md, docs/ELECTRICAL.md), for elec.py and the KiCad
bridge. router/src/extra.rs reads the same file: keep the two alike."""
import json, os, re, subprocess, sys


def read(path):
    """The file without its comment lines, its `about` texts and whatever is still null."""
    def known(v):
        if isinstance(v, dict):
            return {k: known(x) for k, x in v.items() if x is not None and k != "about"}
        return [] if isinstance(v, list) and None in v else [known(x) for x in v] if isinstance(v, list) else v
    spec = known(json.loads(re.sub(r"(?m)^[ \t\r]*//.*$", "", open(path, encoding="utf-8").read())))
    spec.setdefault("nets", {})
    return spec


def expand(spec, names):
    """{net: its needs}. A key is a net's name, or else a pattern for whole names; later entries add
    to earlier ones. A current without its amperes or its source can't be worked with and is left out,
    and so is a switching net without the time of its edge."""
    names, out = {n for n in names if n}, {}
    for key, s in spec["nets"].items():
        try:
            hit = [key] if key in names else sorted(filter(re.compile(f"(?:{key})\\Z").match, names))
        except re.error as e:
            sys.exit(f"no net is called `{key}`, and it isn't a pattern either: {e}")
        for n in hit:
            t = out.setdefault(n, {})
            for k, v in s.items():
                t[k] = {**t[k], **v} if isinstance(v, dict) and isinstance(t.get(k), dict) else v
    for t in out.values():
        if "current" in t and not (t["current"].get("avg") and t["current"].get("from")):
            del t["current"]
        if "switch" in t and not t["switch"].get("tr"):
            del t["switch"]
    return out


def solder_mask(path):
    """Thickness (mm) and permittivity of the mask on the outer layers, from a KiCad board's stackup."""
    text = open(path, encoding="utf-8", errors="replace").read()
    m = re.search(r'\(layer "[FB]\.Mask"\s*((?:\([^()]*\)\s*)*)\)', text)
    def of(key, usual):
        v = m and re.search(rf"\({key} ([\d.]+)", m.group(1))
        return float(v.group(1)) if v else usual
    return of("thickness", 0.01), of("epsilon_r", 3.3)


def ohms(names, copper, gaps, er, mask, planes, beside, asked):
    """What `swiftroute ohms` answers: {query: {layer: numbers}}. All in mm; `planes` are layer numbers, and
    `beside` says how far ground poured on a layer keeps from its tracks. Layers without a plane are left out."""
    if not asked:
        return {}
    nm = lambda v: str(int(round(v * 1e6)))
    lines = [f"layer L{k} h" for k in range(len(names))]
    lines += [" ".join(["copper", *map(nm, copper)]), " ".join(["gaps", *map(nm, gaps)]), " ".join(["#er", *(f"{e:g}" for e in er)]),
              f"#mask {nm(mask[0])} {mask[1]:g}", *(f"#plane L{k}" for k in sorted(planes)), *(f"#beside L{k} {nm(d)}" for k, d in sorted(beside.items()))]
    prog = os.path.join(os.path.dirname(os.path.dirname(os.path.realpath(__file__))), "bin", "swiftroute")
    r = subprocess.run([prog, "ohms", "-", *asked], input="\n".join(lines) + "\n", capture_output=True, text=True)
    if r.returncode:
        sys.exit(f"the impedances can't be worked out: {r.stderr.strip()}")
    out = {q: {} for q in asked}
    for q, *w in map(str.split, r.stdout.splitlines()):
        layer = q.split("@")[1] if "@" in q else w.pop(0)
        if w[0] != "-":
            out[q][int(layer[1:])] = [float(x) for x in w if x[0].isdigit()]
    return out
