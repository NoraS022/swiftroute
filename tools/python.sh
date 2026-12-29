# Sourced by bin/swiftroute-kicad and bin/swiftroute-elec: the first Python that has KiCad's module.
kicad_python() {
    for p in "$KICAD_PYTHON" python3 /usr/bin/python3 /Applications/KiCad/KiCad.app/Contents/Frameworks/Python.framework/Versions/Current/bin/python3; do
        [ -n "$p" ] && command -v "$p" >/dev/null && "$p" -c 'import importlib.util as u, sys; sys.exit(u.find_spec("pcbnew") is None)' 2>/dev/null && { echo "$p"; return 0; }
    done
    return 1
}
