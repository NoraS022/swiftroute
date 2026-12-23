# Other people's work

No source code from another project was knowingly copied into this repository. What wend uses:

| Project | License | How wend uses it |
|---|---|---|
| [Rattle](https://github.com/anthropics/rattle) | Apache-2.0, with further notices in its `NOTICE` | The verified build compiles with it and links its standard library into the program. Anyone who distributes that program must pass on Rattle's license and notices |
| Rust | MIT or Apache-2.0 | The test build compiles with it and links its standard library |
| [KiCad](https://www.kicad.org/about/licenses/) | GPL-3.0 or later | `bridge/kicad_bridge.py`, `tools/elec.py`, `tools/judge.py` and `tools/randboard.py` load its Python module, `pcbnew`. The router and checker don't: they exchange text files with the bridge. So those four files, and `tools/elec_test.py`, are under GPL-3.0-or-later, and the rest of wend is under [LICENSE](LICENSE) |
| NumPy | BSD-3-Clause | `tools/elec.py` |
| ngspice | mostly BSD | Run as a separate program, optional |

The algorithms come from published papers, named in [docs/DESIGN.md](docs/DESIGN.md). Freerouting (GPL-3.0) was studied and benchmarked. Its idea of rerouting single connections is used; its code is not.
