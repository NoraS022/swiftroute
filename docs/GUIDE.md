# Getting the best results from SwiftRoute

From a placed KiCad board to a routed one. New here? Start with [TUTORIAL.md](TUTORIAL.md). The steps are in order of how much they matter.

```bash
W=~/swiftroute;  B="python3 $W/bridge/kicad_bridge.py"
mkdir work && cp BOARD.kicad_pcb work/board.kicad_pcb && cp BOARD.kicad_pro work/board.kicad_pro   # always a copy
cd work

$B export board.kicad_pcb board.wb --elec board.elec.json --trust-zones planes     # 1. what the board needs
swiftroute route board.wb --out r --pause never --tries 4                                # 2. route
swiftroute look board.wb r/routes.wr                                                     # 3. what is open?
swiftroute edit board.wb r/routes.wr edits.txt                                           # 4. finish by hand (AGENTS.md)
python3 $W/tools/elec.py board.wb board.elec.json --routes r/routes.wr             # 5. is it good electrically?
$B import board.kicad_pcb r/routes.wr routed.kicad_pcb --map board.wb.json         # 6. back to KiCad
kicad-cli pcb drc --severity-error routed.kicad_pcb                                # 7. KiCad has the last word
```

Steps 2 to 5 need no KiCad. Go round 3, 4, 5 until both the open list and the electrical list are empty, or what is left is a decision for the designer.

## 1. Tell it what the board needs

**The electrical spec is worth more than any setting.** On twelve test boards it took the checks over their limit from 155 to 8, with the same router. Write `board.elec.json` from the schematic and the datasheets (how to find each figure: [EXTRA.md](EXTRA.md)):

- `current` for every net above about 0.3 A: average, peak, source pads, load pads, allowed drop (1% of the rail is a fair start);
- `switch` for whatever switches fast: half bridges, gates, bootstrap, buck nodes;
- `noise_mv` for whatever is read as an analog value or compared: sense lines, dividers, feedback, crystal;
- `fast` for buses and clocks, `pairs` for differential ones.

Say which numbers are guesses. A wrong spec gives a confident wrong layout.

**Planes.** Which option fits:

| Board | Export with |
|---|---|
| One inner ground plane, signals on the others | nothing special |
| Two ground planes and not enough room | `--route-planes --plane-only In1.Cu`: one stays whole, tracks may use the other |
| No ground plane at all | nothing special; then `import --ground GND` pours ground over what is left free, on every layer |
| Ground poured on outer layers too | add the pours *before* export, and `--trust-zones planes` |
| Existing tracks to keep | `--keep all` |

**Placement decides most of it.** If the same few nets fail with every seed, look where they fail. Moving one part, or swapping two GPIOs, does more than an hour of routing.

## 2. Route

- `--tries 4`: seeds differ, and the best is kept. It takes four threads and four times the memory. Without it, try `--set seed=2`, `3`, ... one at a time.
- Fewer vias: `--set shake=9`.
- Differential pairs run side by side by themselves, at the class's pair gap, with even lengths. `report.txt` says how much of each pair does (`pair A / B: 90% side by side`). `--set pair=300` holds them together harder, `pair=0` leaves them alone.
- The defaults are tuned. Change other settings only against a measurement.

## 3 and 4. Finish

A few nets left open is normal on a dense board. **Don't rerun everything for them**: `swiftroute edit` closes them in seconds, and leaves the rest alone. Begin with `auto * push=5` and `tidy *`. For what resists, follow AGENTS.md: ask for the ways out, write a dozen rival plans, let `--rivals` pick. On Agent Bud this closed the last 5 of 131 nets and took the vias from 652 to 579.

**Give the board its electrical spec before `tidy *`.** `tidy` removes copper that isn't needed to join a net. It leaves alone the nets that the spec (`export --elec`) gives a current, but without a spec it can't tell a useful parallel track from a useless one. Agent Bud was tidied without one, and the estimated heating of its two core supplies about doubled.

## 5. Judge it electrically

Look at the worst ratios first. What helps with each:

| Over the limit | Try |
|---|---|
| drop, heat | `width NET 1.0`, then a second `wire` in parallel on another layer |
| via heat | `via NET x,y` beside the hot one, within the widened track |
| noise | `del` the victim, `auto` it with `by=x,y` or `layers=` away from the source named in the report |
| inductance | `del` it with what stands in its straight way, and `auto` it first, in a group |
| bare | `auto NET layers=F` (a layer with ground beside it) |

Then score again. An edit that cures one check can hurt another.

## 7. Before you make it

- SwiftRoute's checker decides clearances and connections of what it sees. KiCad's DRC also sees courtyards, silkscreen, thermal spokes and the final pours, so run it on the imported board.
- The electrical figures compare layouts. They are not a measurement: confirm anything close to a limit.

## Several boards or agents at once

| | Time | Memory |
|---|---|---|
| `look`, `verify` | 10 to 400 ms | 12 MB |
| `edit` with `wire`, `del`, `width` | 10 to 100 ms | 12 MB |
| `edit` with `auto` | 0.3 to 10 s a plan | 60 to 350 MB a thread, for that time |
| `elec.py --routes` | 1 to 8 s | 60 to 140 MB |
| `route`, one seed | 5 s to 10 min | 60 to 600 MB |
| KiCad's DRC | 4 s | 2.2 GB |

So let many agents share the desk, but run KiCad's DRC one at a time and only at the end. Agents may share one `routes.wr` (edits take turns), or each work on a copy of a region or an idea.
