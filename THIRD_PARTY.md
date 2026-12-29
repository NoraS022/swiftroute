# Other people's work

No source code from another project was knowingly copied into this repository. What SwiftRoute uses:

| Project | License | How SwiftRoute uses it |
|---|---|---|
| Rust | MIT or Apache-2.0 | SwiftRoute compiles with it and links its standard library |
| [KiCad](https://www.kicad.org/about/licenses/) | GPL-3.0 or later | `bridge/kicad_bridge.py`, `tools/elec.py`, `tools/spec.py`, `tools/judge.py` and `tools/randboard.py` load its Python module, `pcbnew`. The router and checker don't: they exchange text files with the bridge. So those files, and `tools/kicad.py` and `tools/elec_test.py` beside them, are under GPL-3.0-or-later, and the rest of SwiftRoute is under [LICENSE](LICENSE) |
| NumPy | BSD-3-Clause | `tools/elec.py` |
| ngspice | mostly BSD | Run as a separate program, optional |

The algorithms come from published papers, named in [docs/DESIGN.md](docs/DESIGN.md). Freerouting (GPL-3.0) was studied and benchmarked. Its idea of rerouting single connections is used; its code is not.
