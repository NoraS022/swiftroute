---
name: swiftroute
description: Route a PCB (from KiCad, or any program that writes Specctra DSN) with SwiftRoute, a small grid router with a separate checker with no UI, and collaborate with it. When it pauses, read its ask.md, draw or steer the hard nets with hints, and resume. Can also produce a few diverse routing candidates and rank them by SPICE estimates. Use when the user wants a board routed (or partly routed), mentions SwiftRoute (formerly wend), routing candidates, or wants an agent to help a router through a congested area.
---

# Routing with SwiftRoute

**Start here:** `docs/GUIDE.md` is the shortest way to a good board, with the commands in order. `docs/AGENTS.md` is the desk: `swiftroute look` (a picture of where a net may run) and `swiftroute edit` (many edits in one file). Use the desk to finish or improve a routed board. The pause and hints loop below is older and slower; use it to steer the router *before* a board is routed.

KiCad stays the design tool: schematic, placement, net classes, zones and rule areas all live there. `swiftroute` takes over routing only. The loop:

```
KiCad board ──export──► board.wb ──swiftroute route──► routes ──import──► KiCad board (copy) ──► KiCad DRC
                                       │  ▲
                              pause: ask.md  hints
                                       ▼  │
                                     you (the agent)
```

Paths: `W=~/swiftroute` (the project), `B=$W/bridge/kicad_bridge.py`. `swiftroute` is `$W/target/release/swiftroute`; build it with `cargo build --release` in `$W` if it isn't there (4 seconds).

**Not a KiCad board?** SwiftRoute reads Specctra DSN itself: `swiftroute route board.dsn --out r --pause never --edge MM`, then the user imports `r/routes.ses`. After desk edits, `swiftroute ses board.wb routes.wr out.ses`. See `$W/docs/DSN.md`; DSN lacks currents, noise limits, holes, the layer stack and the edge rule: run `swiftroute extra board.dsn`, fill in the form as `$W/docs/EXTRA.md` says (from schematic and datasheets, guesses marked, one round of questions to the user), and route with `--extra board.extra.json`.

**Never write to the user's board.** Copy the `.kicad_pcb` and its `.kicad_pro` into a work directory, which must hold the `.kicad_pro` because net classes live there. Import into a new file. Tell the user where it is and let them decide whether to merge it.

## 1. Export

```bash
mkdir -p work && cp BOARD.kicad_pcb work/board.kicad_pcb && cp BOARD.kicad_pro work/board.kicad_pro
python3 $B export work/board.kicad_pcb work/board.wb
```

It prints the net count, the pour nets (not routed), the plane layers (vias only) and the grid. Options worth knowing:
- `--keep all`: keep existing tracks and route only what is missing. The default `pours` strips the tracks of nets SwiftRoute will route.
- `--pitch MM`: leave it. Fine pins get their own ways out, and `route` tries other pitches itself while nets are open.
- `--current NET=AMPS`: widens a net's tracks by IPC-2221.
- `--pair P,N`: diff pairs named `X_P/X_N`, `X_DP/X_DM` or `X+/X-` are found by themselves. They come out side by side with even lengths; `report.txt` gives the share of each. If one is low, look at its pads: swapped order or crowding there is the usual cause.
- `--match NAME=NET,NET:TOL_MM`: length matching.
- `--priority CLASS=N`, `--noisy CLASS`, `--quiet CLASS`: routing order and crosstalk spacing.
- `--thermal pth|all|none`: room for thermal spokes around poured pads.
- On a board without a ground plane, `import ... --ground GND` pours ground over the free room on every layer after routing. Fast signals then have ground beneath them.
- `--route-planes`: allow tracks on full inner pours. This routes more signals, but the tracks cut the plane, and plane-only nets can lose their connection. Run KiCad's DRC and look at that net's unconnected items. On Agent Bud it completed 128 of 131 nets but split GND into 48 islands; without it, 113 nets and no islands, with fewer connections open in all. Leave it off unless the plane is spare.
  - On a board with two planes of one net, price one of them out with a hint for every net, `prefer * In1.Cu 10000`, and route on the other. BLDC routed all 112 nets that way, with 15 mm on In1.
  - If outer pours will be added after routing (a finish step), add them *before* export. Pass `--trust-zones planes` so that each pad on an outer pour gets a via down to an inner plane, and `--thermal roomy` to keep spoke room. Otherwise tracks chop the later pour into islands.
- `--elec SPEC.json`: tell the router each net's current, switching speed and noise limit (docs/ELECTRICAL.md). **Use it whenever a board carries more than about half an ampere or has analog inputs.** Write the spec from the schematic and datasheets, and say which figures are guesses. Then score the result with `python3 tools/elec.py ROUTED.kicad_pcb SPEC.json` and look at each check over its limit.
- `--guard-pours auto` (the default) keeps tracks off the fill of poured power nets but lets vias through. It stops a track from splitting a VBUS pour in two.

Poured nets such as GND are not routed as wires. A pad on a layer where its net has a zone is joined by the zone. Any other pad gets a short track and a via down to the zone, placed *first*, before the signals. The report shows this as `net GND fanned out: N pads with a via to its zone`.

## 2. Route

```bash
swiftroute route work/board.wb --out work/r1            # pauses when stuck (default --pause stuck)
echo $?
```

| Exit | Meaning | Next |
|---|---|---|
| 0 | Every net routed, and the checker accepts it | Import |
| 3 | Paused | Read `work/r1/ask.md`, write hints, resume |
| 4 | Finished with some nets unrouted. The rest is clean | Import, or resume with hints |
| 2 | The checker refused the routing (a bug in SwiftRoute: report it) | Read `report.txt` |
| 1 | Error (bad file, bad option) | Read the message |

Every run writes `state.ws`, `routes.wr`, `metrics.txt` and `report.txt`. **A route is reported clean only if the checker accepts it.** The checker decides clearance between every pair of copper pieces, keepouts and the board edge, drill spacing, and the connectivity of every routed net. That holds whatever the router or your hints did.

If clashes remain when negotiation ends, SwiftRoute gives up single wires rather than whole nets. A net it cut appears in `report.txt` as `net NAME partial K of M pads joined`. Its kept copper is clean and stays on the board; only the missing pads need a hint, another run or hand routing. After legalisation SwiftRoute repairs what it can through free room, and by ripping up and refitting a few low-priority nets; `report.txt` lists these as `repaired NAME` and `rerouted NAME through …`. Then it trims vias: each complete net is routed again alone with vias 4× dearer and kept if it needs fewer (`trimmed N vias …`; `--set via_trim=0` turns this off). Last come group moves, where a net and up to 3 neighbours shift together to save vias (`shook N vias down to M …`; `--set shake=0` turns them off). The line `negotiated N iterations; …` says how far negotiation got. On a dense board the default run takes minutes; `--set iters=40 --set pres_growth=150 --set stall=8` gives the older, faster and weaker run. The `time …` lines at the end of `report.txt` show where the time went. `--tries 4` routes four seeds on four threads and keeps the best: about 1–2 more nets on a congested board, for 4× the memory.

## 3. When it pauses: read ask.md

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

### How to think about it

The router is a negotiated-congestion grid router (PathFinder). It is good at many small decisions and bad at global ones. Help where it is bad:

- **A wall.** A keepout, a row of pads or a fixed power trace splits the board, and nets cross it the long way or not at all. Find the gap in the maps and send the net through it with `through NET POINT`. Or move it to the other layer: `prefer NET F.Cu 300` makes F.Cu dearer, so the net prefers the other side.
- **Two nets fighting over one channel.** Order them with `first A B`, or push one aside with `avoid B * i0,j0 i1,j1 800`.
- **An escape problem.** Fine-pitch pins under a congested IC each need a short exit and a via. Draw one or two by hand with `lock`, then let the router follow.
- **A net that matters electrically** (a gate drive, a sense line, a clock) and should take a particular path. Draw it with `lock`. Hand routing beats rules here.
- **Too many vias.** `set shake 8` runs more rounds of the group moves that save vias. For one net, `vias NET 300`.
- **Not worth it.** If a net belongs to a pour or should be routed by hand in KiCad, use `skip NET`.

## 4. Write hints and resume

The full list is in `$W/docs/FORMATS.md`. The ones you will use most:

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

## 5. Back to KiCad, and check

```bash
python3 $B import work/board.kicad_pcb work/rN/routes.wr work/routed.kicad_pcb --map work/board.wb.json
cp work/board.kicad_pro work/routed.kicad_pro
python3 $B drc work/routed.kicad_pcb
```

The import removes the tracks the export stripped, adds the routes and refills zones. KiCad's DRC is the second opinion. Any clearance or hole error is a disagreement with the checker, and therefore a bug in SwiftRoute or the bridge, so report it. Expect warnings about libraries and the unconnected items of nets left unrouted.

## 6. Candidates (optional)

Use these when the user wants alternatives to compare, such as signal integrity or via count:

```bash
swiftroute candidates work/board.wb --out work/cands --keep 3 --tries 6
python3 $B spice-eval work/cands/cand-* --board work/board.kicad_pcb --map work/board.wb.json
```

- `candidates` routes several variants: seed, via cost, and preferred directions.
- It keeps only those not beaten on every score (unrouted nets, length, vias, crosstalk, skew).
- Of those, it keeps at most `--keep` that differ most from each other. Near-copies count as one.
- `work/cands/candidates.md` compares them.
- `spice-eval` estimates each net's R, L and C from length, width and stackup (Hammerstad–Jensen microstrip and stripline) and the coupling between neighbours. It then runs ngspice for delay and crosstalk on the longest and most coupled nets.

These are estimates for **ranking**, not a field solver. Say so when you report them. Any candidate can be resumed with hints like a paused run: `swiftroute resume work/cands/cand-2/state.ws …`.

## Reporting to the user

Give them:
- the routed count (for example "87 of 103 nets");
- the checker's verdict;
- KiCad's DRC summary;
- the nets left and why;
- the path of the routed copy;
- what you steered by hand and why.

Never call a board done while nets are unrouted.
