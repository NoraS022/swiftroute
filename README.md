# wend

wend is a small PCB router with no UI. You keep designing in KiCad. wend does the routing, and an LLM agent can step in where rules alone fall short.

- **Text in, text out.** wend reads a board exported from KiCad and writes routes, metrics and a resumable state. When it gets stuck, it writes `ask.md` and exits. An agent reads that file, answers with hints (draw a wire, route through a point, avoid a box, change the order) and resumes. `skill/SKILL.md` teaches the loop.
- **Checked by a verified checker.** Clearance and connectivity are checked by `check/`, a small Rattle library whose functions carry proved contracts. The router is an untrusted heuristic: it can be clever or wrong, and only routing the checker accepts is reported clean. Hand-drawn wires and hints get no special treatment.
- **A few candidates, not a tree of them.** `wend candidates` routes variants and keeps at most `--keep` of them. A kept variant can't be worse on every score than another, and the variants must differ from each other. The bridge can estimate RLC and coupling for each and rank them with ngspice.

```
bridge/kicad_bridge.py   KiCad ⇄ wend: export, import, DRC, SPICE estimates (Python, pcbnew)
check/                   the verified checker (Rattle .rt, specs and proofs in AnTT)
wend/                    the router (Rattle's Rust dialect, .rs: safe by proof, no contracts)
skill/SKILL.md           how an agent runs the pause → hints → resume loop
docs/GUIDE.md            how to get the best results, step by step
docs/AGENTS.md           look at a board and edit it without KiCad: pictures, bulk edits
docs/ELECTRICAL.md       currents, noise, heat: the spec, the measurements, the method
docs/FORMATS.md          every file format and hint
docs/DESIGN.md           algorithms, research, and what exactly is verified
tools/smoke.py           builds the router with plain rustc for quick tests (contracts stripped)
```

## Quick start

```bash
B=bridge/kicad_bridge.py
cp my.kicad_pcb work/board.kicad_pcb && cp my.kicad_pro work/board.kicad_pro
python3 $B export work/board.kicad_pcb work/board.wb
wend route work/board.wb --out work/r1          # exit 3: paused, see work/r1/ask.md
wend resume work/r1/state.ws --hints hints.txt --out work/r2
python3 $B import work/board.kicad_pcb work/r2/routes.wr work/routed.kicad_pcb --map work/board.wb.json
python3 $B drc work/routed.kicad_pcb
```

## Building

The real build is Rattle under Bazel. Every proof must check, or the build fails:

```bash
bazel build //check:wend_check //wend:wend      # proved
bazel run //wend:wend -- help
bazel build //wend:wend_fast                    # same code, proofs not checked, whole-program O3
```

This needs the Rattle toolchain at `../rattle/rattle` (see `MODULE.bazel`), built from source with its `bootstrap.sh`.

For quick tests without Rattle, `python3 tools/smoke.py DIR` strips the contract lines and builds the same sources with rustc. That binary is **not** verified. Use it to develop the heuristics, not to sign off a board.

## Status

See `docs/BENCHMARK.md`. In short, on the rustc test build:

| Board | Nets complete | Vias | Time, one thread | KiCad DRC errors |
|---|---|---|---|---|
| BLDC controller v3 (4 layers, 190 parts), 3 of 4 seeds | 112 of 112 | 159 to 165 | 36 to 64 s | 0 |
| Agent Bud Rev 0.2 (6 layers, 0.09 mm rules) | 126 of 131 | 652 | 10 min | 28, all starved thermals |
| Agent Bud, finished by an agent at the desk (`docs/AGENTS.md`) | **131 of 131** | 579 | | 27, all starved thermals |
| BLDC, seed 4, finished at the desk | **112 of 112** | 155 | | 0 |
| 12 random boards with electrical specs | all | | 5 to 38 s | 0 |

On the 80 BLDC nets that Freerouting 2.4.1 also finished, wend used 86 vias and Freerouting 116.

**The code since v0.2.0 has not been through the Rattle build**, so for it only the checker's own proofs stand. The Rattle build passed on 2026-12-20: `bazel build //check:wend_check //wend:wend` proves the checker's contracts and that the router has no undefined behaviour. The result is `bazel-bin/wend/wend`, 727 KB. The results above came from the `tools/smoke.py` build. The proved binary gives byte-identical routes on BLDC, in the same time and memory. Breaking `touch` or `reach` on purpose makes the build refuse them.
