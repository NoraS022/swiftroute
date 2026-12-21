#!/usr/bin/env python3
"""Builds wend with plain rustc, for fast testing while Rattle isn't at hand.

This is a test harness, not a release: it strips the checker's contracts (so nothing is proved)
and compiles the Rust-dialect router as ordinary Rust. Rattle's build (`bazel build //wend`) is the
real one; the two read the same sources.

    tools/smoke.py BUILD_DIR      # prints the path of the built binary
"""

import pathlib
import re
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent


def strip_contracts(text: str) -> str:
    out = []
    for line in text.splitlines():
        s = line.strip()
        if s.startswith("#![targets") or s == "#![total]" or s == "#[total]":
            continue
        if re.match(r"^(requires|ensures)\b", s) or re.match(r"^ghost \{.*\};$", s):
            continue
        out.append(line)
    return "\n".join(out) + "\n"


def main() -> None:
    build = pathlib.Path(sys.argv[1]).resolve()
    (build / "wend_check" / "src").mkdir(parents=True, exist_ok=True)
    (build / "wend" / "src").mkdir(parents=True, exist_ok=True)
    (build / "Cargo.toml").write_text('[workspace]\nmembers = ["wend_check", "wend"]\nresolver = "2"\n'
                                      "[profile.release]\nopt-level = 3\ndebug = 1\noverflow-checks = true\n")
    (build / "wend_check" / "Cargo.toml").write_text(
        '[package]\nname = "wend_check"\nversion = "0.0.0"\nedition = "2024"\n')
    (build / "wend" / "Cargo.toml").write_text(
        '[package]\nname = "wend"\nversion = "0.0.0"\nedition = "2024"\n'
        '[dependencies]\nwend_check = { path = "../wend_check" }\n')
    lib = strip_contracts((ROOT / "check" / "src" / "lib.rt").read_text())
    (build / "wend_check" / "src" / "lib.rs").write_text("#![allow(unused_labels)]\n" + lib)
    dst = build / "wend" / "src"
    for f in dst.glob("*.rs"):
        f.unlink()
    for f in (ROOT / "wend" / "src").glob("*.rs"):
        shutil.copy(f, dst / f.name)
    r = subprocess.run(["cargo", "build", "--release", "--quiet"], cwd=build)
    if r.returncode != 0:
        sys.exit(r.returncode)
    print(build / "target" / "release" / "wend")


if __name__ == "__main__":
    main()
