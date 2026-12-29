# SwiftRoute

SwiftRoute is a small, independent PCB router with no UI. You keep designing in your PCB program. SwiftRoute does the routing, and an LLM agent can step in where rules alone fall short.

- **Text in, text out.** SwiftRoute reads a board from KiCad, or from any program that writes Specctra DSN, and writes routes, metrics and a resumable state. When it gets stuck, it writes `ask.md` and exits. An agent reads that file, answers with hints (draw a wire, route through a point, avoid a box, change the order) and resumes. `swiftroute docs pause` teaches the loop.
- **Judged by a separate checker.** `check/` is 200 lines of exact integer arithmetic that decide clearance and connectivity. The router can be clever or wrong: only routing the checker accepts is reported clean, and hand-drawn wires and hints get no special treatment.
- **A few candidates, not a tree of them.** `swiftroute candidates` routes variants and keeps at most `--keep` of them. A kept variant can't be worse on every score than another, and the variants must differ from each other. The bridge can estimate RLC and coupling for each and rank them with ngspice.

## Documentation

| Read | For |
|---|---|
| [docs/INSTALL.md](docs/INSTALL.md) | what you need, and how to build it |
| [docs/TUTORIAL.md](docs/TUTORIAL.md) | a first board in ten minutes, without KiCad |
| [docs/GUIDE.md](docs/GUIDE.md) | the best result on a real board, step by step |
| [docs/DSN.md](docs/DSN.md) | boards from other PCB programs, through Specctra DSN and SES |
| [docs/EXTRA.md](docs/EXTRA.md) | what a DSN file can't say (currents, noise, holes, layer stack), and how to fill it in |
| [docs/ELECTRICAL.md](docs/ELECTRICAL.md) | currents, noise and heat: the spec, the measurements, the method |
| [docs/DESK.md](docs/DESK.md) | look at a board and edit it without KiCad: pictures and bulk edits |
| [docs/PAUSE.md](docs/PAUSE.md) | steer the router with hints when it stops and asks |
| [docs/COMMANDS.md](docs/COMMANDS.md) | every command, option and exit status |
| [docs/FORMATS.md](docs/FORMATS.md) | every file format and hint |
| [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md) | when something goes wrong |
| [docs/DESIGN.md](docs/DESIGN.md) | the algorithms, the research, and what the checker guarantees |
| [docs/BENCHMARK.md](docs/BENCHMARK.md) | results, also against nine other open-source routers |

```
bridge/    KiCad to SwiftRoute and back: export, import, DRC, SPICE estimates (Python, pcbnew)
check/     the checker, and its specification as tests
router/      the router and the agent's desk
tools/     electrical scores, benchmarks, random boards
examples/  a tiny board (also as DSN), and electrical specs of two real ones
bin/       the commands: swiftroute, swiftroute-kicad, swiftroute-elec
skills/    teaches an agent the whole loop; the folder is also a Claude Code plugin
```

## The ways in and out

![KiCad boards enter through the bridge, others as Specctra DSN with an optional extra file. Both become board.wb, which every command reads. The routes return through the bridge or as a session file.](docs/img/entrypoints.svg)

## Quick start

```bash
export PATH="$PWD/bin:$PATH"                                     # the first run builds it: Rust 1.85 or later, no other libraries
swiftroute route examples/tiny.wb --out work/tiny                # does it work?

mkdir -p work && cp my.kicad_pcb work/board.kicad_pcb && cp my.kicad_pro work/board.kicad_pro
cd work
swiftroute-kicad export board.kicad_pcb board.wb
swiftroute route board.wb --out r --pause never                                        # exit 4: a few nets left
swiftroute look board.wb r/routes.wr                                                   # which ones?
swiftroute-kicad import board.kicad_pcb r/routes.wr routed.kicad_pcb --map board.wb.json
cp board.kicad_pro routed.kicad_pro && swiftroute-kicad drc routed.kicad_pcb
```

With another PCB program, or without KiCad's Python: `swiftroute route board.dsn --out r`, then import `r/routes.ses` ([docs/DSN.md](docs/DSN.md)). `swiftroute extra board.dsn` writes a form for what such a file can't say.

For a board that carries real current, say so first: with the extra file ([docs/EXTRA.md](docs/EXTRA.md)), or for KiCad the same file as `--elec` ([docs/GUIDE.md](docs/GUIDE.md)).

## Status

An experiment that works, by one author, not yet used for a board that was made. In short (more in [docs/BENCHMARK.md](docs/BENCHMARK.md)):

| Board | Nets complete | Vias | Time, one thread | KiCad DRC errors |
|---|---|---|---|---|
| BLDC controller v3 (4 layers, 190 parts), 3 of 4 seeds | 112 of 112 | 159 to 165 | 36 to 64 s | 0 |
| Agent Bud Rev 0.2 (6 layers, 0.09 mm rules) | 126 of 131 | 652 | 10 min | 28, all starved thermals |
| Agent Bud, finished by an agent at the desk (`docs/DESK.md`) | **131 of 131** | 579 | | 27, all starved thermals |
| BLDC, seed 4, finished at the desk | **112 of 112** | 155 | | 0 |
| 12 random boards with electrical specs | all | | 5 to 38 s | 0 |
| 13 popular open-source boards, such as HackRF One and LumenPnP | 7 boards in full, 99% of all connections | | 17 to 441 s | 0 |

**Complete is not the same as ready to make.** The two real boards were routed without an electrical spec. Scored against a draft spec with estimated currents, the finished Agent Bud has 50 of 155 checks over their limit, among them its core supplies ([examples/agentbud](examples/agentbud/README.md)).

On the 80 BLDC nets that Freerouting 2.4.1 also finished, SwiftRoute used 86 vias and Freerouting 116.

**Against nine other open-source routers** on 16 boards, SwiftRoute gets 15 clean in KiCad; KiCadRoutingTools and trouting get 14. It uses the least memory (83 MB in the middle case), the least CPU time and the fewest vias, and holds differential pairs together best. Those boards were also used to improve it. Of four large boards that it had never seen, it got two clean at first sight and left 2 and 3 connections open on the others. fastroute is quicker on small boards. Boards with very tight fine-pitch chips can still end with a few connections open.

**How far to trust it.** The checker's code was formally proved to meet its specification, with proofs that aren't part of this repository. `cargo test` compares it with a second, plainly written copy of that specification on millions of cases. The router is ordinary safe Rust with no claim beyond that. Run KiCad's DRC on every finished board.


## License

- **SwiftRoute** is free to use, change and share, commercially too, under the [SwiftRoute Small Company License](LICENSE). The exception is use for the benefit of a company with 50 or more people, or 10,000,000 USD or more in yearly revenue: that needs a separate license, so ask first. This makes SwiftRoute source-available, not open source.
- **The files that work with KiCad's Python module** are under the [GPL, version 3 or later](LICENSE-GPL-3.0.txt), because KiCad is: `bridge/kicad_bridge.py`, `tools/elec.py`, `tools/spec.py`, `tools/kicad.py`, `tools/elec_test.py`, `tools/judge.py` and `tools/randboard.py`. The router doesn't link to them; they exchange text files.
- **To ask for a separate license:** the contact address is not set yet.

**Can I use it?** A large company here is one with 50 or more people or 10,000,000 USD or more in yearly revenue, affiliates included. The [license](LICENSE) is what counts; this is a summary.

| You | Free? |
|---|---|
| are a person or a smaller company, and use it for your own or other small companies' work | yes |
| sell your own product to a large company, or through one | yes |
| have a large company make or assemble your boards | yes |
| design something that a large company ordered from you | ask first |
| work at a large company and use it there | ask first |

`swiftroute docs` prints most of the manual, for agents that only have the program. What changed is in [CHANGELOG.md](CHANGELOG.md). What SwiftRoute builds on is in [THIRD_PARTY.md](THIRD_PARTY.md).
