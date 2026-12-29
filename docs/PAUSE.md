# Steering the router with hints

`swiftroute route` pauses when it is stuck (`--pause stuck`, the default): it writes `ask.md`, ends with exit status 3, and waits for hints. Use this to steer a board *before* it is routed. To finish a board that is routed but for a few nets, the desk is quicker and stronger ([DESK.md](DESK.md)).

```
board.wb ──swiftroute route──► exit 3, ask.md ──► you write hints ──swiftroute resume──► ... ──► exit 0 or 4
```

## Read ask.md

`ask.md` holds:
- why it stopped, and the counts of routed, failed and blocked nets;
- the grid: cell (i, j) is at KiCad `(x0 + i·pitch, y0 + j·pitch)` mm, and the layers by index;
- the worst nets in detail: status and reason, the nets they clash with, their pads as cells and mm, and a map of each routing layer around the problem;
- one line for each other problem net;
- the hints it refused last time, with reasons.

Map symbols:

| Symbol | Meaning |
|---|---|
| `.` | free |
| `#` | blocked (keepout, edge, or too close to fixed copper) |
| `:` | kept clear around another net's track |
| lowercase letter | a net's track |
| UPPERCASE letter | a net's pad area |
| `*` | via |
| `!` | clash |
| `?` | the pads this net must reach |

Large maps are downsampled; the note under each map gives the scale. Zoom in with:

```bash
swiftroute show work/r1/state.ws --layer B.Cu --box 400,90 660,200 --net NET
```

## How to think about it

The router is a negotiated-congestion grid router (PathFinder). It is good at many small decisions and bad at global ones. Help where it is bad:

- **A wall.** A keepout, a row of pads or a fixed power trace splits the board, and nets cross it the long way or not at all. Find the gap in the maps and send the net through it with `through NET POINT`. Or move it to the other layer: `prefer NET F.Cu 300` makes F.Cu dearer, so the net prefers the other side.
- **Two nets fighting over one channel.** Order them with `first A B`, or push one aside with `avoid B * i0,j0 i1,j1 800`.
- **An escape problem.** Fine-pitch pins under a congested IC each need a short exit and a via. Draw one or two by hand with `lock`, then let the router follow.
- **A net that matters electrically** (a gate drive, a sense line, a clock) and should take a particular path. Draw it with `lock`. Hand routing beats rules here.
- **Too many vias.** `set shake 8` runs more rounds of the group moves that save vias. For one net, `vias NET 300`.
- **Not worth it.** If a net belongs to a pour or should be routed by hand in KiCad, use `skip NET`.

## Write hints and resume

The full list is in [FORMATS.md](FORMATS.md#hints). The ones you will use most:

```
first CON_RX CON_TX
through CON_RX 430,100,B.Cu                      # a point it must pass
through CON_RX @43.4,10.4,B.Cu                   # the same point, in KiCad mm
lock GHA @37.86,39.62,F.Cu @39.0,39.62,F.Cu @39.0,39.62,B.Cu @45.0,45.62,B.Cu
#        corner points: 45° then straight between them; same i,j on two layers = a via
avoid * F.Cu 300,120 340,160 600
prefer I_A B.Cu 60
vias SWDIO 300
skip USB_CC2
set iters 60
finish                                           # stop negotiating and keep what is clean
```

```bash
swiftroute resume work/r1/state.ws --hints work/h1.txt --out work/r2
```

- Write a new hint file for each round, and use a new `--out` each time so earlier rounds stay to compare against.
- `lock` checks your wire against fixed copper before it accepts it.
- Other nets are ripped up around a locked wire.
- A refused hint never stops the run. Look for it under "Hints that were refused" in the next ask.md.
- Stop when the remaining nets are better routed by hand in KiCad, or after the user's budget. Usually a few rounds are enough. Then `finish`.

## What it does by itself

If clashes remain when negotiation ends, SwiftRoute gives up single wires rather than whole nets. A net it cut appears in `report.txt` as `net NAME partial K of M pads joined`. Its kept copper is clean and stays on the board; only the missing pads need a hint, another run or hand routing. After legalisation SwiftRoute repairs what it can through free room, and by ripping up and refitting a few low-priority nets; `report.txt` lists these as `repaired NAME` and `rerouted NAME through …`. Then it trims vias: each complete net is routed again alone with vias 4× dearer and kept if it needs fewer (`trimmed N vias …`; `--set via_trim=0` turns this off). Last come group moves, where a net and up to 3 neighbours shift together to save vias (`shook N vias down to M …`; `--set shake=0` turns them off). The line `negotiated N iterations; …` says how far negotiation got. On a dense board the default run takes minutes; `--set iters=40 --set pres_growth=150 --set stall=8` gives the older, faster and weaker run. The `time …` lines at the end of `report.txt` show where the time went. `--tries 4` routes four seeds on four threads and keeps the best: about 1–2 more nets on a congested board, for 4× the memory.

## Candidates

Use these when the user wants alternatives to compare, such as signal integrity or via count:

```bash
swiftroute candidates work/board.wb --out work/cands --keep 3 --tries 6
swiftroute-kicad spice-eval work/cands/cand-* --board work/board.kicad_pcb --map work/board.wb.json
```

- `candidates` routes several variants: seed, via cost, and preferred directions.
- It keeps only those not beaten on every score (unrouted nets, length, vias, crosstalk, skew).
- Of those, it keeps at most `--keep` that differ most from each other. Near-copies count as one.
- `work/cands/candidates.md` compares them.
- `spice-eval` estimates each net's R, L and C from length, width and stackup (Hammerstad–Jensen microstrip and stripline) and the coupling between neighbours. It then runs ngspice for delay and crosstalk on the longest and most coupled nets.

These are estimates for **ranking**, not a field solver. Say so when you report them. Any candidate can be resumed with hints like a paused run: `swiftroute resume work/cands/cand-2/state.ws …`.
