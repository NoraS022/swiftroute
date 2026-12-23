# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright 2026 nora. This file only; the rest of SwiftRoute is under LICENSE.
"""Reads what a board's circuit needs (docs/EXTRA.md, docs/ELECTRICAL.md), for elec.py and the KiCad
bridge. router/src/extra.rs reads the same file: keep the two alike."""
import json, re, sys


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
