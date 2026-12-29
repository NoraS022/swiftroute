# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright 2026 nora. This file only; the rest of SwiftRoute is under LICENSE.
"""Where KiCad's command-line program is: $KICAD_CLI, else on the PATH, else where macOS keeps it."""
import os, shutil

MAC = "/Applications/KiCad/KiCad.app/Contents/MacOS/kicad-cli"


def cli():
    found = os.environ.get("KICAD_CLI") or shutil.which("kicad-cli") or (MAC if os.path.exists(MAC) else None)
    if not found:
        raise SystemExit("kicad-cli not found: install KiCad, or set KICAD_CLI to its full path")
    return found
