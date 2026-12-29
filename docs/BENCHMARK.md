# Benchmark

`tools/bench.py` takes each board through export, route (several times), import and KiCad's DRC, on a scratch copy:

```bash
python3 tools/bench.py --swiftroute BIN --work DIR --runs 2 \
    --board NAME=BOARD.kicad_pcb[:EXPORT_OPTS[:ROUTE_OPTS]] --board tiny=examples/tiny.wb
```

## Results, 2026-12-20

- **Build:** the rustc build (O3, overflow checks on).
- **Second compiler:** the same code built with a verifying compiler wrote the same routes and ran at the same speed and memory: BLDC took 56.8 s and 299 MB, and Agent Bud with In2 open took 255 s and 350 MB.
- **Library tie-breaking (fixed):** on Agent Bud the two builds first disagreed, with 119 and 118 nets. Nets of equal rank were sorted with `sort_unstable_by_key`, and the two standard libraries order such ties differently. The sort now uses the whole (rank, net) key, and both builds write byte-identical routes.
- **The tables are from before that fix.** Under the new fixed order:
  - BLDC routes 80 of 103 nets (it was 79).
  - Agent Bud with In2 open routes 117 of 131 (it was 119), with 0 KiCad DRC errors. KiCad then reports 125 unconnected items, not 73: 3V3_AON (40), GND (30), VDD_0V9 (23) and VSYS (12). Those are poured nets whose zones the In2 tracks cut up. That is the price of `--route-planes`.
- **Machine:** one core of the development machine, with other jobs running alongside.
- **Repeatability:** routing is deterministic for a given seed, so the runs of each board gave identical results.

| Board | Layers | Grid | Export | Route (median) | Peak memory | Nets connected | Vias | Checker | KiCad DRC errors | KiCad unconnected items (input → routed) |
|---|---|---|---|---|---|---|---|---|---|---|
| `examples/tiny.wb` | 2 | 0.1 mm | – | 0.01 s | 18 MB | 4 of 4 | 1 | clean | – | – |
| BLDC controller v3 (190 parts) | 4 (2 planes) | 0.1 mm, 702×722 | 10.5 s | 57 s | 302 MB | 79 of 103 | 175 | clean | **0** | 378 → 88 |
| Agent Bud Rev 0.2, In2 kept a plane | 6 | 0.05 mm, 1752×270 | 3.5 s | 433–617 s | 349 MB | 96 of 131, GND fanned out | 540 | clean | **0** | 499 → 197; GND fully connected |
| Agent Bud Rev 0.2, In2 open to tracks | 6 | 0.05 mm | 3.4 s | 248 s | 341 MB | 119 of 131, GND fanned out | 732 | clean | **0** | 499 → 73; 39 of them GND islands |

For comparison, Agent Bud's own notes (`docs/BOARD.md` in that project) give Freerouting 2.4.1's result on the same placement, with In2 open:
- 1 h 52 min with 8 threads and 100 passes;
- 34 connections on 26 nets left open;
- 7 DRC errors.

SwiftRoute's run with In2 open:
- 4 min on one thread;
- 12 nets left open, 11 signal nets plus part of GND, with GND split into islands by signal tracks on In2;
- 0 DRC errors.

Those Freerouting numbers come from the Agent Bud project's notes. The same-day rerun is in the next section.

## Head-to-head with Freerouting 2.4.1, 2026-12-21

**Out of date:** Freerouting 2.6.0 is much faster than the 2.4.1 used here. See [the comparison of 2026-12-24](#against-the-other-open-source-routers-2026-12-24).

Same machine (i5-13600KF, 14 cores / 20 threads), same placements, judged the same way: a copy of each result, zones refilled, `kicad-cli pcb drc --severity-all`. No extra GND pours were added for either router. Runtime and memory come from `tools/measure.py`, which samples the whole process tree from /proc every 0.25 s. Average cores is CPU time ÷ wall time. Freerouting ran with `-mp 100` and a 5 GB memory cap; its default thread count here is 19 (`-mt`).

| Run | Nets complete | Unconnected items | DRC errors | Track | Vias on routed nets | Wall | CPU | Avg cores | Peak threads | Peak / mean memory |
|---|---|---|---|---|---|---|---|---|---|---|
| Agent Bud, SwiftRoute | **115/131** | 132 | **0** | **3,082 mm** | 648 (+187 GND fan-out) | **289 s** | **288 s** | 1.00 | 1 | **341 / 322 MB** |
| Agent Bud, Freerouting, 19 threads | 108/131 | **30** | 3 (clearance) | 4,139 mm | 560 incl. 74 pre-placed micro | 6,896 s | 7,538 s | 1.09 | 57 | 2,561 / 1,712 MB |
| BLDC, SwiftRoute | 88/112 | 93 | **0** | 1,788 mm | 173 new (corrected, as below) | **60 s** | **60 s** | 0.99 | 1 | **299 / 288 MB** |
| BLDC, Freerouting, 19 threads ⚠ | 83/112 | 109 | 75 | 2,821 mm | 163 | 1,278 s | 1,383 s | 1.08 | 57 | 2,402 / 2,069 MB |
| BLDC, Freerouting, `-mt 1` ⚠ | 89/112 | 104 | 91 | 3,323 mm | 206 | 1,347 s | 1,580 s | 1.17 | 58 | 1,496 / 1,388 MB |

| Agent Bud, SwiftRoute, per-wire legalisation | **116/131** | 57 (42 of them GND) | **0** | 3,492 mm | 855 through + 74 pre-placed micro (all vias) | **230 s** | **229 s** | 1.00 | 1 | **404 / 379 MB** |
| BLDC, SwiftRoute, per-wire legalisation | **92/112** | **22** | **0** | 2,467 mm | 260 new (corrected: none of the 72 old vias were kept) | **55 s** | **55 s** | 0.99 | 1 | **318 / 308 MB** |
| BLDC, Freerouting, fair task, 19 threads | 75/112 | 46 | 20 (18 clearance, 2 starved_thermal) | 2,671 mm | 163 | 1,428 s | 1,561 s | 1.09 | 58 | 2,352 / 2,254 MB |

**Per-wire legalisation, same day.** These two rows come from the change described in DESIGN.md (Legalisation). Since then, a clashing wire is given up rather than its whole net:
- **Agent Bud:** unconnected items fell from 132 to 57. 42 of the 57 are GND islands: GND relies on the In2 zone, which signal tracks on In2 split, and no extra pours were added. Outside GND, SwiftRoute leaves 15 open items and Freerouting 26.
- **BLDC:** unconnected items fell from 93 to 22.
- **Cost:** both boards gain track and vias, because copper that used to be thrown away is kept.

**Agent Bud.** Both routers could put tracks on In2.
- **Where SwiftRoute wins:** it is 24× faster, uses 7.5× less memory and 26% less track, and has no DRC errors.
- **Where Freerouting wins:** it leaves far fewer connections open, 30 against 132.
- **Why SwiftRoute's open count was high:** this run predates per-wire legalisation (below). SwiftRoute then dropped any net it couldn't finish cleanly. Its 15 dropped nets include the big power nets 3V3_AON (40 items), VDD_0V9 (23) and VSYS (12). Freerouting leaves a few gaps spread over many nets.
- **Via trade:** SwiftRoute uses more signal vias than Freerouting in exchange for less track: 585 new against 332 for the per-wire run, counted by position and net (both keep the board's 148 old ones). All of them are 0.15 mm through vias, which the design already needs; SwiftRoute adds no microvias.
- **Freerouting's progress:** it reached 31 unrouted after about 70 minutes, then stalled. Its violation count stayed at 181 until it finished.

**BLDC: the ⚠ rows are not a fair comparison.** Freerouting was given a task with the poured nets removed. Importing its session then deleted those nets' 297 vias and 174 tracks, which inflates its unconnected count. Restoring that copper gives 38 unconnected but 164 shorts, because Freerouting never knew the copper was there. A fair rerun must pass that copper to Freerouting as fixed obstacles.

**Fair BLDC run.** `fr_bldc_fair` passes the poured nets' 174 track segments and 297 vias to Freerouting as keepouts, each grown by 300 µm (the POWER class) or 250 µm (GND, to cover the HV signal class). After the import, that copper is copied back before judging.
- **Result:** 75/112 nets complete, 46 unconnected and 20 DRC errors, against SwiftRoute's 92/112, 22 and 0.
- **Time and memory:** Freerouting took 24 min and 2.35 GB, SwiftRoute 55 s and 318 MB.
- **Biases:**
  - Against Freerouting: the grown keepouts are conservative and leave it a little less room.
  - ~~For Freerouting: it starts without the 72 pre-placed signal vias that SwiftRoute has to keep.~~ Wrong: the BLDC export strips them too, and no SwiftRoute run kept any of them. Both routers start from the same board.
- **Vias (corrected):** SwiftRoute adds 260 vias on the routed nets, Freerouting 163, so 60% more, not the 188 first written here. Matching vias by position and net (`vias3.py`) found the error.

**Threads.** Freerouting averaged 1.1 cores whether given 19 threads or 1. Its extra threads add memory, not speed, so a single-threaded SwiftRoute is not losing on cores.

**Load.** Other work kept the 1-minute load between 3 and 90 during the Freerouting runs, so its wall times are pessimistic. CPU time is the fairer figure.

**Via cost.** Standard through vias aren't priced per hole at prototype fabs. Price is set by the smallest hole, the layer count and the special via types (via-in-pad, blind/buried, microvias). In volume, drilling time grows with hole count. The real costs of extra through vias are clearance holes cut into the planes and, on fast nets such as DDR, about 1 nH and a stub per via. `set via_cost` and `vias NET PERCENT` trade vias against length.

## Notes

- **Every KiCad DRC error found along the way was in the bridge's geometry, not in routing that the checker had accepted.** All are fixed:
  - a net-tie bridge polygon was missing;
  - track ends grazed pads instead of sitting on them;
  - thermal spokes were starved;
  - keepouts sampled too coarsely, or skipped for an outline that was 98% of its box.
- **Correctness cost three BLDC nets.** The keepout fix grows non-rectangular rule areas and outline notches by one sampling step, so they cover every sliver, and BLDC dropped from 82 to 79 nets. Before, the keepouts were tighter but could leave copper too close to an edge.
- **Export of the BLDC board takes 10 s.** It samples the area outside the rounded board outline on a fine grid. That is slow but harmless.
- **Agent Bud with In2 as a plane varied in time (433–617 s) but not in result.** Other jobs on the machine are the likely cause.

## v0.2.0: longer negotiation, repair and rip-up, 2026-12-21

What changed (DESIGN.md has the details):
- **Negotiation runs longer and keeps its best.**
  - Defaults: 200 iterations, price growth ×1.2 per iteration, stop after 60 without a new best.
  - Legalisation starts from the iteration with the fewest nets clashing.
  - The old defaults (40 iterations, ×1.5, stop after 8) quit at iteration 25 on BLDC with 36 nets clashing.
- **Repair.** Dropped and cut nets try again through free room only.
- **Rip-up repair.** An incomplete net may rip up to 3 lower-priority nets and refit them. The change stays only if more nets end up complete.
- **Via cost 1600, was 800.** Over three BLDC seeds this gave about 17% fewer vias for about one connection less.
- **Bridge: no vias on net-tie bridges.** KiCad treats the bridge as no-net copper. An SH_C via inside NT3 drew one hole-clearance error, the first DRC error since the bridge fixes. The export now bans vias there, grown by the hole clearance.
- **Fixed: false `partial` lines.** A pad sharing a grid cell with the net's first pad was counted as unjoined.

| Run | Nets complete | Unconnected items | DRC errors | Track | New vias on routed nets | Wall | Avg cores | Peak / mean memory |
|---|---|---|---|---|---|---|---|---|
| BLDC, SwiftRoute v0.2.0 | **105/112** | **8** | **0** | 3,081 mm | 271 | **565 s** | 1.00 | **302 / 293 MB** |
| BLDC, Freerouting, fair task | 75/112 | 46 | 20 | **2,671 mm** | **163** | 1,428 s | 1.09 | 2,352 / 2,254 MB |
| Agent Bud, SwiftRoute v0.2.0, In2 open | **128/131** | 50 (48 GND islands, 2 signal) | **0** | **3,938 mm** | 544 | **505 s** | 1.00 | **391 / 368 MB** |
| Agent Bud, SwiftRoute v0.2.0, planes kept free | 113/131 | **21** (all signal) | **0** | 3,556 mm | 522 | 1,892 s | 1.00 | 406 / 350 MB |
| Agent Bud, Freerouting, In2 open | 108/131 | 30 (26 signal, 4 GND) | 3 | 4,139 mm | **332** | 6,896 s | 1.09 | 2,561 / 1,712 MB |

- **Against v0.1.0:**
  - BLDC went from 92 to 105 complete nets, and from 22 to 8 unconnected.
  - Agent Bud with In2 open went from 116 to 128 complete, and its signal nets from 15 to 2 unconnected.
- **Planes kept free:** routing without `--route-planes` leaves the ground plane whole, with no GND islands. It completes fewer nets, but leaves the fewest connections open of any run. That is the setup to use when the board relies on its planes.
- **Vias:** SwiftRoute still adds about 1.6–1.7× Freerouting's vias. Part of that is the extra nets it completes. Raise `via_cost`, or use `vias NET PERCENT` on fast nets, where vias matter.
- **Load and timing:**
  - Up to three SwiftRoute runs shared the machine. The BLDC run took 565 s here; alone it took 292 s with via cost 800.
  - The planes-free Agent Bud run took 1,447 s alone with via cost 800.
  - CPU time equals wall time for SwiftRoute: it uses one core.

## Timing, per stage

Every stage of every run is wall time from `tools/measure.py`. Freerouting's DSN was prepared once beforehand and isn't counted. The judge (KiCad zone refill and DRC) is the same for both routers and was first timed in later runs.

| Run | Export | Route | Import | Total |
|---|---|---|---|---|
| BLDC, Freerouting, fair task | – | 1,427.7 s | 0.5 s | 1,428.2 s |
| BLDC, SwiftRoute v0.2.0 | 20.1 s | 565.1 s | 2.1 s | 587.2 s |
| Agent Bud, Freerouting, In2 open | – | 6,896.0 s | 0.5 s | 6,896.5 s |
| Agent Bud, SwiftRoute v0.2.0, In2 open | 3.4 s | 505.1 s | 1.3 s | 509.8 s |
| Agent Bud, SwiftRoute v0.2.0, planes kept free | 3.6 s | 1,891.7 s | 1.0 s | 1,896.3 s |

**Inside SwiftRoute.** Since v0.2.0, `report.txt` ends with `time` lines. On BLDC (v0.2.0 defaults, one run beside other jobs, 457 s in all):

| Phase | Time | Share |
|---|---|---|
| Setup: read the board, build the grid and clearance maps | about 0.5 s | 0.1% |
| Negotiation, 200 iterations | 454.0 s (2.27 s each) | 99.4% |
| Legalisation | 0.02 s | – |
| Repair | 0.5 s | 0.1% |
| Rip-up repair | 1.9 s | 0.4% |
| Length tuning | 0 s | – |
| Checker | 0.1 s | – |

A search counter showed why negotiation dominates. Over 30 iterations it made 4,728 A* searches, which expanded 191 M cells, about 40,000 per search. 1,152 of the searches failed inside their local window and fell back to searching the whole board, and those took 59 M of the expansions. Inflating the heuristic (weighted A*, ×1.2 and ×1.5) made routing *slower* and worse. History cost dwarfs the heuristic, so the search stays close to Dijkstra, and worse paths make more clashes to reroute.

## Experiments after v0.2.0, BLDC, 2026-12-21

All of these ran on the same BLDC export, several at a time on the 14-core machine, so the times are relative. Connected means the checker's count of joined nets, of 103.

| Change | Seeds | Connected | Vias | Route time | Negotiation |
|---|---|---|---|---|---|
| v0.2.0 defaults | 1, 2 | 98, 97 | 271, 245 | 412, 351 s | 2.0, 1.8 s per iteration |
| Weighted A* ×1.2 / ×1.5 | 1 | 96 / 92 | 280 / 250 | 583 / 849 s | 2.9 / 5.7 s per iteration |
| Reroute only clashing branches | 1, 2 | 95, 98 | 259, 246 | 276, 175 s | 1.6, 0.9 s per iteration |
| … and history step 15 | 1, 2 | 94, 96 | 248, 284 | 310, 411 s | |
| … and history step 60 | 1, 2 | 96, 98 | 255, 253 | 429, 389 s | |
| … and **history step 100** | 1–4 | 98, 101, 97, 97 | 263, 310, 272, 275 | 279–365 s | 1.3–1.7 s per iteration |
| … and starting present cost 20 / 150 | 1, 2 | 96, 99 / 94, 96 | | 301–391 s | |
| … and growth ×1.1, 300 iterations | 1, 2 | 98, 96 | 271, 257 | 434, 359 s | |
| Local negotiation in rip-up, against none | 3, 4 | 97, 97 / 97, 97 | | | |
| Best of 4 seeds, `--tries 4` (old history step) | 1–4 | best 5 nets unrouted, against 5–8 | | 330–557 s on 4 threads | |

Adopted: branch-only rerouting, history step 100 and `--tries`. Local negotiation stays in, but it didn't change these results.

## Complete routes, 2026-12-21

### BLDC: 112 of 112 nets, no DRC errors

BLDC has two ground planes, In1 and In2. The board as shipped runs 1,102 mm of tracks on In2, and its README says spare GPIOs were left unconnected for lack of room. So the plane layers are routable. This run lets SwiftRoute use them but keeps In1 nearly whole:

```
python3 bridge/kicad_bridge.py export board.kicad_pcb board.wb --route-planes      # guards pours (default auto)
swiftroute route board.wb --out out --pause never --tries 4 --hints in1.txt          # in1.txt: prefer * In1.Cu 10000
```

| | SwiftRoute, this run | SwiftRoute v0.2.0 | Freerouting 2.4.1 |
|---|---|---|---|
| Nets complete (KiCad) | **112 / 112** | 105 / 112 | 75 / 112 |
| Unconnected items | **0** | 8 | 46 |
| DRC errors | **0** | 0 | 20 |
| Vias on signal nets | 231 | 197 | 163, with 37 nets unfinished (an earlier version of this table said 104, which was wrong) |
| Track length | 2,774 mm | | |
| Copper per layer | F 916, B 918, In2 924, **In1 15 mm** | | |
| Route time, wall | 166 s (4 seeds on 4 threads; seed 1 alone 76 s) | 565 s | 1,428 s |
| Route peak / mean memory | 1,295 / 1,037 MB (4 threads) | 302 MB | 2.35 GB |
| Cores used, mean | 2.65 | 1 | 1.2 |

Seeds 2 to 4 left 1, 1 and 2 nets unrouted; `--tries` keeps the best one.

Three changes got it there:

- **Pour guards that vias can pass.** `--guard-pours` used to give each guarded pour's fill to its net as copper, which kept other nets' vias out too. One +13V pad was then boxed in on F.Cu with no way down. Guards are now `guard` lines: no track of another net may run there, but a via may pass, and the pour fills around it. The checker doesn't see guards, since they aren't copper.
- **A price on In1** (`prefer * In1.Cu 10000`, a hint for every net): In1 carries 15 mm of track, against 561 mm when it was free.
- **Four seeds.**

### Agent Bud: ground complete, 127 of 131 nets

Agent Bud's finishing step pours ground on F.Cu, B.Cu and In4.Cu after routing. Tracks routed without those pours in mind chopped them into islands, and squeezed thermal spokes. So the pours now go on before export:

```
python3 tools/ab_finish.py placed.kicad_pcb board.kicad_pcb                 # the project's pours, added first
python3 bridge/kicad_bridge.py export board.kicad_pcb board.wb --keep all --route-planes \
        --trust-zones planes --thermal roomy
swiftroute route board.wb --out out --pause never --hints in4.txt                 # prefer * In4.Cu 10000
```

- `--trust-zones planes` counts only inner planes as joining a poured net's pads. Each ground pad on F.Cu or B.Cu then gets a via down to In2 or In4, and no outer pour island is left on its own.
- `--thermal roomy` reserves spoke room around SMD ground pads, except where another net's pad is close.

The bridge also had a bug, found here and fixed: with `--keep all` it grouped pads joined by copper into one terminal, and a pour filled before export joined every ground pad on its layer. The router then saw no pad needing a via, and 77 ground pieces were left unconnected.

| | Nets complete | Unconnected | DRC errors |
|---|---|---|---|
| SwiftRoute v0.2.0, In2 open, finish pours after | 129 / 131 | 2 | 27 starved thermals |
| SwiftRoute, pours before export (this run) | 127 / 131, **GND complete** | 4 | 23 starved thermals |
| Freerouting, finish pours after | 109 / 131 | 26 | 3 clearance, 3 starved thermals |

The four nets left (SW_0V9, VBAT, VBUS, VDD_CPU) all end at one tight cluster: the 0.4 mm-pitch U6 chip-scale package, with L2 and U11 beside it and the J5 camera connector under it on B.Cu. Their classes ask for 0.15 and 0.3 mm tracks. Route time was 802 s on one thread, with 441 MB peak memory.

### Via trimming, BLDC

The complete BLDC route above, seed 1 only, with the new trimming pass (one thread each, capped at 1 GB):

| Via price in the trim | Vias | Track | Nets complete | Unconnected | DRC errors | Trim time | Route time | Peak memory |
|---|---|---|---|---|---|---|---|---|
| no trim | 231 | 2,774 mm | 112 / 112 | 0 | 0 | – | 76 s | about 350 MB |
| 4× | 207 | 2,814 mm | 112 / 112 | 0 | 0 | 6.1 s | 63 s | 318 MB |
| 8× (now the default) | **200** | 2,857 mm | 112 / 112 | 0 | 0 | 7.1 s | 65 s | 315 MB |

Freerouting has 163 vias on signal nets here but completed only 75 nets.

Trim variants, same route (all 112 / 112, no DRC errors): busiest nets first, 202 vias; no history cost in the trim, 202; a 20% wrong-direction surcharge in the trim (`trim_wrong=20`), 199; that with no history and vias 16× dearer, 197 vias but 2,921 mm of track. With every other net standing as a wall, the trim has little more to give. Kept as settings (`trim_hist`, `trim_wrong`), defaults unchanged.

## Fewer vias than Freerouting, and faster, 2026-12-22

A faster search, a dearer via in negotiation (3200) and group moves (`shake`). Each run is from scratch on one thread, with `prefer * In1.Cu 10000` and otherwise default settings, on a machine busy with other jobs. KiCad judged every board.

| BLDC | Nets complete | Unconnected | DRC errors | Vias | Track | Route time | Peak memory |
|---|---|---|---|---|---|---|---|
| SwiftRoute, seed 1 | 112 / 112 | 0 | 0 | 165 | 2,880 mm | 36 s | 378 MB |
| SwiftRoute, seed 2 | 112 / 112 | 0 | 0 | **159** | 2,865 mm | 43 s | 363 MB |
| SwiftRoute, seed 3 | 112 / 112 | 0 | 0 | 163 | 2,864 mm | 64 s | 384 MB |
| SwiftRoute, seed 4 | 111 / 112 | 1 | 0 | 155 | 2,864 mm | 64 s | 380 MB |
| SwiftRoute v0.3.0, seed 1 | 112 / 112 | 0 | 0 | 200 | 2,857 mm | 65 s | 315 MB |
| Freerouting 2.4.1, fair run | 75 / 112 | 46 | 20 | 163 | | 1,428 s | 2.35 GB |
| The board as shipped | complete | | | 173 | | | |

Vias are counted on the 115 signal nets, kept and new alike. A router that leaves nets out also leaves out their vias, so compare on the nets both finished:

| Signal nets that Freerouting finished | Freerouting | SwiftRoute, seed 2 | SwiftRoute v0.3.0 | Shipped board |
|---|---|---|---|---|
| Fair run, 80 nets | 116 | **86** | 109 | 92 |
| `fr_bldc_all`, 92 nets | 131 | **105** | 135 | 115 |

Where the gains came from:

- **Search.** Step prices in a table, neighbours already reached more cheaply skipped first, a radix queue in place of a binary heap, and a lower bound that knows about vias and wrong-direction prices. An iteration of negotiation went from about 1,100 ms to 200–460 ms.
- **Via price 3200 in negotiation, not 1600.** The via count barely moved, but in a sweep with group moves off, all 6 runs (seeds 1–3, wrong-direction charge 60 and 30) joined all 103 nets. At 1600, 1 seed in 4 did.
- **Group moves.** 186–192 vias down to 155–165, in 20–39 s. They need patience: capped at 8 rounds of negotiation per move they stuck at 175 vias, against 156 with 16 or more. A wrong-direction charge of 5% in these moves beat 20% and 60%.

Agent Bud, same export as the 127 / 131 run above, seed 1: 126 of 131 nets by SwiftRoute's checker, 652 vias against 779, 607 s against 802 s, 613 MB. Still not complete.


## Electrical quality, 2026-12-23

The same router with and without the electrical spec (`export --elec`), scored by `tools/elec.py` (ELECTRICAL.md says how, and what the figures are not). The settings were tuned on six random boards. The table is **twelve other boards** (`randboard.py motor|sensor|power 3..6`), seen only once, after tuning. Every board in both rows is complete with no DRC errors.

| 12 unseen boards, 856 checks | Over the limit | Drop | Heat | Via heat | Noise | Inductance | No ground beside | Copper loss | Track | Vias | Route time, all |
|---|---|---|---|---|---|---|---|---|---|---|---|
| Without the spec | 155 | 38 | 55 | 10 | 7 | 7 | 38 | 35.1 W | 14,715 mm | 306 | 130 s |
| With it | **8** | 0 | 2 | 1 | 1 | 4 | 0 | **1.2 W** | 14,927 mm | 473 | 194 s |

It costs 55% more vias, mostly in parallel on high-current nets, and half as much time again. The random boards put currents up to 15 A on plain tracks, where a designer would often pour copper, so the loss without the spec is worse than a careful human's baseline would be. The eight left are small overshoots but for one: a via of `motor6`'s bus, 34 K against 10.

On the six tuning boards: 94 of 483 over the limit without the spec, 7 with it.

BLDC, routed **without** the spec so far (its rail currents and noise limits are estimates):

| | Over the limit | Not joined | Copper loss | Largest failures |
|---|---|---|---|---|
| SwiftRoute, 159 vias | 7 of 121 | 0 | 0.88 W | I_A, I_B and I_C pass the bridge's switching loops; +3V3 drops 37 mV against 33 |
| Freerouting, fair run | 43 of 115 | 36 | 1.12 W | nets not joined |

Not done yet: BLDC with the spec, and Freerouting on the random boards.

## The agent's desk, 2026-12-23

| Board | Router alone | Finished at the desk | Checked by |
|---|---|---|---|
| Agent Bud | 126 of 131 nets, 652 vias | **131 of 131, 579 vias** | SwiftRoute's checker; KiCad: 0 unconnected, 27 DRC errors, all starved thermals (28 before) |
| BLDC, seed 4 | 111 of 112 nets, 155 vias | **112 of 112, 155 vias** | SwiftRoute's checker; KiCad: 0 unconnected, 0 DRC errors |

85 of Agent Bud's 652 vias joined nothing that wasn't joined without them. `tidy *` removes them on nets that carry no current by the spec. The router now prunes such copper itself; that has only been tested on boards where there was none.

**Electrically it isn't ready.** Scored afterwards against a draft spec (`examples/agentbud`, all currents estimated), this layout has 50 of 155 checks over their limit. The router's own version had 54 of 151, with 5 nets open. `tidy`, run without a spec, raised the estimated heating of VDD_0V9 from 59 to 105 K and of VDD_CPU from 44 to 102 K; the limit is 10 K.

Cost on these boards: `look` 25 to 30 ms and 12 MB, `verify` 0.1 to 0.5 s and 12 MB, `edit` without `auto` 10 to 100 ms. Twelve edits to one file at the same moment took 115 ms and all went in. `elec.py --routes`, without KiCad, agrees with the KiCad version within 0.05 of a limit on all 160 checks of two boards, in a third of the memory.

## Through Specctra DSN, 2026-12-23

The same boards, but read from KiCad's DSN export by SwiftRoute itself and sent back as a session, which KiCad's own importer read. Seed 1 unless it says otherwise.

| Board | Nets routed | Vias | Time | Too close, by KiCad's exact shapes |
|---|---|---|---|---|
| BLDC v3, `--edge 0.4 --route-planes --plane-only In1.Cu` | 102 of 103 | 154 | about 80 s | 0 of 10,207 pairs |
| the same, `--tries 4` | 103 of 103 | 162 | 110 s, 4 threads | not run |
| BLDC v4-lite-a, two layers, `--edge 0.3` | 36 of 36 | 39 | a few seconds | 0 new (4 at sense ties, as in the original) |
| Agent Bud, six layers, default options, a DSN file of 17 December | 122 of 131 | 504 | 10 min | 0 of 50,921 pairs |

- **Reading:** all 25 DSN files at hand were read. On BLDC, 597 of 599 pads match the bridge's export within 2 nm. The other 2 are pads at odd angles, which the bridge takes as boxes and the DSN reader follows. On Agent Bud all 783 match within 1 um. No wrong net, layer or clearance.
- **Writing:** every routed track and via arrived in KiCad exactly, and no part moved.
- **Not run:** KiCad's full DRC on these boards. The check above covers clearances, hole distances, keepouts and the board's edge. After filling the pours, the only open connections were the net SwiftRoute reported on BLDC, and one ground pad on a cut-off piece of pour on the two-layer board.
- **Agent Bud's file is older than its board.** Three keepouts were added since, so 17 tracks cross them; none cross the keepouts that the file has. The bridge's 126 of 131 came from the current board with a 0.2 mm edge, so the two counts aren't a fair comparison. Export a fresh DSN before routing.

## DSN with the extra file (2026-12-23)

BLDC v3 from its DSN file with `--edge 0.4 --route-planes --plane-only In1.Cu`, with and without an extra file ([EXTRA.md](EXTRA.md)) that holds the spec in `examples/bldc/`, the layer stack and the rules. Scored by `tools/elec.py`; its currents and noise limits are estimates.

| | Seed | Nets complete | Vias | Checks over their limit, of 121 | Worst noise on a joined net |
|---|---|---|---|---|---|
| DSN alone | 1, 2, 3 | 102, **103**, 102 of 103 | 154, 162, 157 | 11, 8, 9 | 22, 21, 23 × its limit |
| With the extra file | 1, 2, 3 | 101, 101, 102 of 103 | 160, 158, 163 | 9, 8, 9 | **6.1, 6.7, 7.8 ×** |

- **What it buys:** the current-sense nets I_A, I_B and I_C pick up about a third of the noise. The drop on +3V3 and the unequal lengths of the USB pair no longer go over.
- **What it costs:** one net more stays open, on average, since quiet and wide nets take room. Close those at the desk ([DESK.md](DESK.md)).
- **What it doesn't solve:** the sense nets are still over their limit. They have to pass the bridge's switching loops, which is a matter of placement.
- **Same input, same instructions:** from the same board and spec, the DSN reader and the KiCad bridge give every net the same wanted widths, layer prices and starting width.
- **Checked in KiCad (seed 2 with the file):** all 2,835 pieces arrived exactly; 0 of 11,089 copper pairs too close, no holes too close, nothing beyond the edge rule or in a keepout. KiCad's full DRC was not run.
- **The empty form changes nothing:** on all 25 DSN files at hand, a board imported with it is routed from the same data as without.

## Against the other open-source routers, 2026-12-24

> **Corrected on the same day.** At first the DSN files of the public boards were exported without the project file, so they carried KiCad's default rules (0.2 mm tracks and clearances) in place of the board's own on eight of ten boards. Freerouting, fastroute and SwiftRoute from DSN were run again with correct files, and the figures here are the new ones. Freerouting went from 6 clean boards to 8.

SwiftRoute at commit 5536ba3, unchanged, against nine other routers on 16 boards. These are first attempts: nothing in SwiftRoute was tuned on these results, and the faults they showed are listed below.

**Method**

- **Boards:** all ten boards with 200 connections or fewer from Koppar's public [autorouter-bench](https://github.com/Koppar-AI/autorouter-bench), and six boards from `tools/randboard.py`. Both sets were picked before any result was seen. Tracks and pours were removed; parts stayed in place.
- **Judge:** KiCad's DRC, with the board's own rules restored first. Only errors that the unrouted board doesn't have are counted. "Clean" means every connection made and no such error.
- **Limits:** 300 s per board, one job at a time, on an i5-13600KF. Memory was capped at 1.5 GB. Runs that this cap stopped or slowed (TraceMaker, trouting, kicad-tools, Freerouting) were repeated with 4 GB, and the repeat is what counts here.
- **Settings:** each router's defaults plus the board's own track, via and clearance sizes. One run per board.
- **Measured:** wall time, CPU time and memory of the whole process tree (`tools/measure.py`'s method).

### Overall, 16 boards, 2,245 connections

| Router | Clean boards: public / random / all | Connections made | DRC errors: copper / solder mask | Vias, against SwiftRoute | Track, against SwiftRoute |
|---|---|---|---|---|---|
| KiCadRoutingTools 376728b | **8** / 6 / **14** | 99.2% | 13 / 0 | 1.84× | 1.02× |
| trouting e795e70 | **8** / 6 / **14** | 98.1% | **0** / 12 | 1.57× | 1.02× |
| TraceMaker 0.12.1 | 7 / 5 / 12 | 99.2% | 1 / 0 | 1.42× | 1.04× |
| **SwiftRoute, KiCad bridge** | 5 / 6 / 11 | 93.0% | 19 / 23 | **1×** | **1×** |
| **SwiftRoute, from DSN** | 5 / 6 / 11 | 90.1% | 5 / 23 | 0.99× | **1×** |
| fastroute 0.2.0 | 4 / 6 / 10 | 98.2% | 5 / 42 | 1.39× | 1.15× |
| Freerouting 2.6.0 | 4 / 4 / 8 | **99.5%** | 44 / 23 | 1.48× | 1.16× |
| Kelvin 0.2.3 | 2 / 1 / 3 | 94.0% | **0** / 0 | 1.47× | 1.22× |
| tscircuit 0.0.1192 | 0 / 0 / 0 | 96.7% | 2,696 / 240 | 1.84× | 1.23× |
| kicad-tools 32aa03d | 0 / 0 / 0 | 60.7% | 72 / 14 | – | – |

Vias and track are compared only on boards that both routers connected fully. KiCadRoutingTools pours its own ground plane, which costs vias and saves track.

### Resources

| Router | Routing time, median / total | With file conversion, median | CPU time, total | Cores, average | Peak memory, median / highest |
|---|---|---|---|---|---|
| fastroute | 3.8 / 231 s | 4.2 s | 865 s | 3.7 | 803 / 1,258 MB |
| **SwiftRoute, from DSN** | 8.7 / 223 s | 9.1 s | 218 s | 1.0 | 114 / 216 MB |
| **SwiftRoute, KiCad bridge** | 8.1 / 318 s | 16.1 s | 313 s | 1.0 | **113** / 195 MB |
| tscircuit | 11.8 / 541 s | 12.3 s | 746 s | 1.4 | 464 / 692 MB |
| Freerouting | 12.4 / 493 s | 12.6 s | 1,369 s | 2.8 | 1,320 / 2,587 MB |
| trouting | 18.0 / 418 s | 18.0 s | 3,011 s | 7.2 | 2,831 / 3,934 MB |
| KiCadRoutingTools | 23.4 / 664 s | 23.4 s | 659 s | 1.0 | 589 / 1,331 MB |
| Kelvin | 35.2 / 554 s | 35.8 s | 677 s | 1.2 | 245 / 1,168 MB |
| TraceMaker (also uses the GPU, not counted) | 121.5 / 2,305 s | 121.5 s | 6,057 s | 2.6 | 2,260 / 3,852 MB |
| kicad-tools | 289.7 / 4,016 s | 289.7 s | 3,996 s | 1.0 | 1,578 / 2,304 MB |

The bridge's export takes 1.6 to 25 s. The DSN files were written beforehand by KiCad and that time isn't counted for any router. Routers that open the KiCad file themselves have reading, and in some cases their own DRC, inside their routing time. trouting uses more memory when it is allowed more attempts side by side: under 1.5 GB it gave almost the same routes, with a median of 32 s.

### Board by board

"err" counts DRC errors.

| Board (connections) | KiCadRoutingTools | trouting | TraceMaker | SwiftRoute, bridge | SwiftRoute, DSN | fastroute | Freerouting | Kelvin | tscircuit | kicad-tools |
|---|---|---|---|---|---|---|---|---|---|---|
| water-level-monitor (52) | clean | clean | clean | clean | clean | clean | clean | clean | 24 err | 1 open, 1 err |
| dual-ipex-csi-interposer (85) | 3 open | clean | clean | clean | clean | clean | clean | 10 open | 17 err | 46 open |
| si-test-board (107) | clean | 12 err | 5 open | 10 err | 23 err | 41 err | 23 err | 20 open | 43 open, 43 err | 103 open |
| pic-programmer (125) | clean | clean | 4 open | 2 err | 2 err | 1 err | 1 err | clean | 87 err | 10 open |
| rp2040-devboard (135) | 16 open, 13 err | 43 open | 9 open | 119 open | 112 open | 14 open | 11 open, 20 err | 22 open | 1171 err | 91 open, 4 err |
| ecp5-bga381-ft2232 (144) | clean | clean | clean | clean | clean | clean | clean | 1 open | 25 open, 36 err | 5 open |
| rp2040-minimal (150) | clean | clean | clean | clean | clean | 1 err | 13 err | 17 open | 176 err | 21 open |
| ender3-loadcell (157) | clean | clean | clean | 38 open | 111 open | 26 open | clean | 18 open | 71 err | 95 open, 2 err |
| pico-vga (180) | clean | clean | clean | 30 err | clean | clean | 3 err | 7 open | 80 err | 94 open, 31 err |
| pmod-i3c-sensor (182) | clean | clean | clean | clean | 3 err | 1 open, 4 err | 4 err | 23 open | 5 open, 92 err | 93 open, 3 err |
| motor3 (141) | clean | clean | clean | clean | clean | clean | clean | 5 open | 215 err | 6 open, 4 err |
| power3 (126) | clean | clean | clean | clean | clean | clean | clean | clean | 212 err | 4 open, 4 err |
| sensor3 (170) | clean | clean | 1 err | clean | clean | clean | 1 err | 3 open | 247 err | 80 open, 11 err |
| motor4 (166) | clean | clean | clean | clean | clean | clean | clean | 4 open | 107 err | 77 open, 4 err |
| power4 (162) | clean | clean | clean | clean | clean | clean | 2 err | 1 open | 131 err | 83 open, 18 err |
| sensor4 (163) | clean | clean | clean | clean | clean | clean | clean | 4 open | 227 err | 73 open, 4 err |

No router got rp2040-devboard clean.

### Electrical score, the six random boards

Scored by `tools/elec.py` against each board's spec. Only "SwiftRoute with the spec" was shown the spec; no other router here can read one.

| Router | Checks over their limit | Drop | Heat | Noise | Copper loss |
|---|---|---|---|---|---|
| **SwiftRoute with the spec** | **4 of 440** | **0** | **0** | **1** | **0.44 W** |
| SwiftRoute, bridge | 70 of 440 | 18 | 27 | 6 | 6.38 W |
| SwiftRoute, DSN | 73 of 440 | 21 | 26 | 4 | 6.75 W |
| KiCadRoutingTools | 81 of 428 | 23 | 25 | 4 | 6.62 W |
| trouting | 96 of 440 | 16 | 33 | 11 | 10.16 W |
| TraceMaker | 100 of 440 | 22 | 33 | 6 | 10.22 W |
| fastroute | 104 of 440 | 21 | 33 | 5 | 12.16 W |
| tscircuit | 104 of 440 | 24 | 34 | 9 | 18.99 W |
| Freerouting | 117 of 440 | 22 | 36 | 7 | 13.70 W |

Left out: Kelvin and kicad-tools, which left connections open that then can't be scored. The spec costs SwiftRoute 22% more vias and takes the median from 8.2 to 14.3 s.

### Signal quality, the public boards

Measured by Koppar's `quality.py`; medians over the boards each router connected fully, so the rows don't cover the same boards.

| | Boards | Fast signals over ground | Pairs kept side by side | Length mismatch in pairs | Path to decoupling capacitors |
|---|---|---|---|---|---|
| The original, routed by a person | 10 | 87.5% | **90.0%** | 0.18 mm | 3.37 mm |
| KiCadRoutingTools | 8 | **94.4%** | 43.7% | **0.15 mm** | **3.34 mm** |
| trouting | 9 | 0.4% | 16.5% | 0.20 mm | 4.81 mm |
| TraceMaker | 7 | 0.6% | 15.8% | 0.71 mm | 3.58 mm |
| **SwiftRoute, bridge** | 8 | 0% | 14.2% | 0.50 mm | 5.00 mm |
| **SwiftRoute, DSN** | 8 | 0% | 35.5% | 0.34 mm | 4.43 mm |
| Freerouting | 9 | 0.4% | 4.0% | 0.39 mm | 4.45 mm |
| fastroute | 7 | 0.5% | 10.1% | 0.38 mm | 12.25 mm |

"Over ground" mostly shows who pours a ground plane. The pours were removed from the boards and only KiCadRoutingTools adds one back.

### What SwiftRoute got wrong

All three are fixed since: see [the next section](#after-the-fixes-2026-12-24).

1. **Shorts that its own checker calls clean** (pico-vga, 13 shorts and 17 errors that go with them; pic-programmer, 1 short). `pad_shape` in `bridge/kicad_bridge.py` puts a pad's copper at its anchor point. When the copper sits to one side, as on 43 pads of the Pico footprint, the router and the checker both look in the wrong place. pico-vga is clean from DSN. From DSN, pic-programmer has another short: a track crosses copper text, which KiCad leaves out of DSN files. Freerouting and fastroute run into the same text.
2. **Pins 0.4 mm apart** (rp2040-devboard, ender3-loadcell). The grid has no legal point at some pads, so their nets stay open. On rp2040-devboard, 0.2 mm tracks with 0.2 mm clearance leave no slack at all, and the chip is turned 45°.
3. **Solder-mask openings are ignored** (si-test-board). Tracks pass where KiCad reports a solder-mask bridge.

### Read these numbers with care

- **The random boards favour SwiftRoute:** they come from this project's own generator, and SwiftRoute was developed on others like them. The public boards are the fairer test.
- **The electrical score favours it too:** the measure and its limits were written for this project.
- **Small set:** 16 boards of at most 182 connections, one run each. Large boards were not tried.
- **Busy machine:** the load averaged 6 to 10 on 20 threads. CPU time is steadier than wall time.
- **Converted input:** tscircuit works from its own format. Some of its errors may come from the conversion.
- **The earlier Freerouting comparison is out of date.** It used 2.4.1. Version 2.6.0 is much faster, and BLDC and Agent Bud have not been rerun with it.

### Not compared

| Router | Why |
|---|---|
| [topola](https://codeberg.org/topola/topola) 2d92f8d | its command line routes one layer; no result on the smallest board after 315 s |
| [route-rnd](http://www.repo.hu/projects/route-rnd/) 0.9.3 | the topological methods crashed or failed, on its own demo too; `horver` took part on five two-layer boards, wrote a result for two and finished none |
| [OrthoRoute](https://github.com/bbenchoff/OrthoRoute) | needs an export from a running KiCad window, and is built for large GPUs |
| OpenAutoRouter | research code with its own input format; it also places parts |
| C-PCB, gridrouter, embeddedci pcb-router | no KiCad or DSN input that could be used as it is |
| metalrouter | needs an Apple GPU |
| lamina | found, not tried |
| KiCad | has no router for whole boards |

Links: [KiCadRoutingTools](https://github.com/drandyhaas/KiCadRoutingTools), [trouting](https://github.com/TommyHolt/trouting), [TraceMaker](https://github.com/DingoOz/TraceMaker), [fastroute](https://github.com/parisxmas/fastroute), [Freerouting](https://github.com/freerouting/freerouting), [Kelvin](https://github.com/hridaya423/kelvin), [tscircuit](https://github.com/tscircuit/tscircuit-autorouter), [kicad-tools](https://github.com/2AMLogic/kicad-tools).

## After the fixes, 2026-12-24

What commits b87e1f5 and d5e60c3 changed, measured the same way as above: KiCad's DRC as judge, 300 s and 1.5 GB per board, one run each. The fixes are off-centre pad copper, ways out for fine pins, solder-mask openings, several KiCad rules that were not read, and a second run on another grid or seed when a few connections stay open.

### The same 16 boards

These boards showed the faults and were used to fix them, so this says the faults are gone. It doesn't say how a new board will go; the next part is about that.

| | Clean: public / random / all | Connections made | DRC errors | Routing time, median / total | Peak memory, median / highest |
|---|---|---|---|---|---|
| Bridge, before | 5 / 6 / 11 | 93.0% | 42 | 8.1 / 318 s | 113 / 195 MB |
| **Bridge, after** | **9 / 6 / 15** | **99.8%** | **0** | 10.0 / 440 s | 114 / 170 MB |
| DSN, before | 5 / 6 / 11 | 90.1% | 28 | 8.7 / 223 s | 114 / 216 MB |
| **DSN, after**, with `--neck` and `--copper-to-hole` | 6 / 6 / 12 | 99.9% | 24 | 12.1 / 494 s | 114 / 196 MB |

- **Bridge:** only rp2040-devboard is unfinished, with 4 of 135 connections open (119 before). The best other router leaves 9 open there.
- **DSN:** si-test-board has 19 solder-mask errors, pic-programmer 2 at copper text, pmod-i3c-sensor 3, and rp2040-devboard 3 open. DSN files carry neither mask openings nor copper text. The cause on pmod-i3c-sensor is not confirmed.
- **Vias**, on boards both connected fully: KiCadRoutingTools uses 1.87×, trouting 1.57×, TraceMaker 1.42×, Freerouting 1.46× and fastroute 1.38× as many as SwiftRoute through the bridge.
- **Electrical score** without a spec: 70 of 440 checks over their limit, as before.

### Boards it had never routed

Nine more public boards of 204 to 313 connections, and six new random ones. "First new version" had the fixes above but nothing learned from these boards. "Now" also has what they taught, so for that column they no longer count as unseen.

| Board (connections) | Before | First new version | Now | KiCadRoutingTools | trouting |
|---|---|---|---|---|---|
| trellis-core (204) | clean | clean | clean | clean | clean |
| cvbs-mipi-bridge (207) | 1 open | clean | 1 open, time limit | clean | clean |
| argos-demo (230) | 2 open, 16 err | 16 err | clean | clean | clean |
| seven (230) | 17 open, 3 err | 2 err | clean | out of memory | time limit |
| rp2350-pico2-bb48 (240) | not readable | not readable | 16 open, time limit | time limit | time limit |
| gmsl-serializer (252) | 15 open | clean | clean | clean | clean |
| ftdi-jtag-programmer (260) | 23 open | clean | clean | clean | time limit |
| bitaxe-ultra (289) | 106 open, 3 err | nothing written | clean | out of memory | time limit |
| xerxes (313) | 49 err | 49 err | clean | out of memory | time limit |
| **Clean, of 9** | 1 | **4** | 7 | 5 | 4 |
| Six random boards | 6 clean | 6 clean | 6 clean | not run | not run |

- **The fair comparison on unseen boards is 4 against 5 and 4**, not 7.
- **The cap was hard on the other two.** KiCadRoutingTools and trouting were not run again with 4 GB here, as they were in the first comparison where the cap mattered. With more memory or time they may finish more.
- **"Now" is two builds.** bitaxe-ultra was run with the last commit, the others with the build just before it. That build wrote nothing for bitaxe-ultra within the limit, because it saved only at the end. argos-demo and cvbs-mipi-bridge were run with both and came out the same.
- **What these boards taught:** clearances set on a footprint, rule areas inside footprints, net names containing `#`, the copper-to-hole rule, a time budget for the last polish, and saving the routes before it.

### Larger boards, 900 s

| Board (connections) | Before | Now |
|---|---|---|
| cm4-lvds-adapter (377) | 15 err | 3 to 5 err, 117 to 139 s |
| cm5io (431) | not readable | out of memory at 1.5 GB |
| scalenode-cm4 (446) | clean | clean, 107 to 111 s, 515 MB |
| rk3328-som-evb (462) | not readable | clean, 180 to 247 s, 269 MB |

Ranges are over the last two builds. cm5io was not readable until the last one.

### BLDC controller v3

Five seeds that each left one connection open now finish by themselves through the second run: 112 of 112 with 162 to 168 vias and no DRC errors, 5 of 5.

### Still open

1. **rp2040-devboard** (4 open) and **rp2350-pico2-bb48** (16 open): fine-pitch chips with almost no room around them.
2. **cvbs-mipi-bridge**: 1 open at 300 s. An earlier build finished it in 180 s on another grid, so this is partly luck.
3. **cm4-lvds-adapter**: solder-mask errors at one pad whose mask opening is smaller than its copper.
4. **cm5io**: memory grows with the number of net classes, seven here, times the size of the board.
5. **DSN** can't carry copper text or mask openings. Use the KiCad bridge when the board is in KiCad.

## Pairs, speed and large boards, 2026-12-24, evening

Commits 686c26a to f648063, judged as before. The other routers' rows are the ones measured above.

| 16 known boards | Clean | Connections | KiCad errors | Vias | Time, median / total | CPU time | Memory, median / highest |
|---|---|---|---|---|---|---|---|
| **SwiftRoute, bridge** | **15** | **99.9%** | **0** | **1×** | 5.6 / **134 s** | **129 s** | **83 / 227 MB** |
| SwiftRoute, DSN | 12 | 99.8% | 22 | 0.98× | 5.6 / 169 s | 165 s | 80 / 283 MB |
| KiCadRoutingTools | 14 | 99.2% | 13 | 1.80× | 23.4 / 664 s | 659 s | 589 / 1,331 MB |
| trouting | 14 | 98.1% | 12 | 1.50× | 18.0 / 418 s | 3,011 s | 2,831 / 3,934 MB |
| TraceMaker | 12 | 99.2% | 1 | 1.37× | 121.5 / 2,305 s | 6,057 s | 2,260 / 3,852 MB |
| fastroute | 10 | 98.2% | 47 | 1.31× | **3.8** / 231 s | 865 s | 803 / 1,258 MB |
| Freerouting | 8 | 99.5% | 67 | 1.40× | 12.4 / 493 s | 1,369 s | 1,320 / 2,587 MB |

With file conversion the median is 6.5 s (19 s before). The machine was probably less busy than during the other routers' runs: the same version took 203 s in total two hours earlier.

| Signal quality, public boards, medians | Pairs side by side | Length mismatch | Fast signals over ground |
|---|---|---|---|
| **SwiftRoute** | **71%** (9% before) | **0.08 mm** (0.67) | 0%, or 91% with `import --ground` |
| KiCadRoutingTools | 44% | 0.15 mm | **94%** |
| Routed by a person | 90% | 0.18 mm | 88% |

**Electrical score:** 6 of 440 checks over their limit with a spec. Without one 80 of 440 (70 before) and 9.7 W of copper loss (6.4 before, KiCadRoutingTools 6.6), nearly all of the rise on motor4.

**Boards never routed before, 900 s, 1.5 GB**

| First sight of version | Board (connections) | SwiftRoute | KiCadRoutingTools | trouting |
|---|---|---|---|---|
| 686c26a | tiliqua-motherboard (531) | nothing written | out of memory | time limit |
| | stm32h7-hdmi-sodimm (567) | 200 err | out of memory | 199 err |
| | discretesim-hwtest (582) | clean | 2 open | clean |
| | kintex-pcie (706) | 8 open | out of memory | time limit |
| f5d2fd5 | buildbotics-controller (890) | **clean**, 573 s | out of memory | out of memory |
| | emberone (1,125) | **clean**, 182 s | out of memory | time limit |
| | stmp157-som-evb | 2 open, time limit | out of memory | time limit |
| | imx8mp-som-evb | 3 open | out of memory | out of memory |

The first four taught the fixes in f5d2fd5 and are all clean since. The memory cap decided most of the other two routers' results here; they were not tried with more. cm5io, too big for 1.5 GB before, is clean in 979 MB.

**Still open:** rp2040-devboard (3 open), rp2350-pico2-bb48 (12), cvbs-mipi-bridge (1), cm4-lvds-adapter (5 mask errors). From DSN, copper text and mask openings are missing.

## Popular open-source boards, 2026-12-29

![SwiftRoute and four other routers on 13 boards](img/popular-boards.svg)

Thirteen well-known boards, routed again from nothing. The makers' parts, outline and rules were kept; their tracks, vias and copper pours were removed. Each result was judged by KiCad 10's own check, counting only errors that the bare board didn't have. SwiftRoute is commit a75610f, the rivals are fastroute 0.2.0, Freerouting 2.6.0, KiCadRoutingTools 376728b and trouting 0.5.2 (e795e70).

### Connections open / rule errors

| Board (connections) | SwiftRoute | SwiftRoute DSN | fastroute | Freerouting | KiCadRoutingTools | trouting |
|---|---|---|---|---|---|---|
| Ferris Sweep (90) | **clean** | 0 / 2 | 1 / 1 | 2 / 2 | no board | no board |
| TOTEM (212) | **clean** | 0 / 8 | 0 / 39 | 0 / 49 | 0 / 71 | 0 / 1 |
| VESC 4 (308) | **clean** | **clean** | **clean** | 1 / 14 | no board | **clean** |
| moteus r5 (319) | 8 / 0 | 32 / 1 | 17 / 0 | 22 / 9 | no board | 6 / 0 |
| Lily58 Pro (322) | **clean** | 0 / 29 | 0 / 17 | 0 / 11 | **clean** | **clean** |
| Corne (482) | 7 / 0 | 98 / 32 | 54 / 46 | 54 / 195 | no board | no board |
| Sofle RGB (529) | **clean** | 0 / 63 | 5 / 18 | 0 / 32 | **clean** | no board |
| USB Armory Mk II (772) | 4 / 0 | 1 / 49 | 193 / 1 | 89 / 23 | no board | **clean** |
| Glasgow C3 (811) | 31 / 0 | 55 / 2 | 83 / 4 | 193 / 13 | no board | no board |
| LumenPnP mainboard (813) | **clean** | 0 / 503 | 56 / 499 | 0 / 499 | no board | no board |
| HackRF One (1,016) | **clean** | 0 / 117 | 27 / 211 | 0 / 218 | no board | no board |
| LibreVNA (1,389) | 13 / 0 | 13 / 23 | 7 / 63 | 23 / 47 | no board | no board |
| A64-OLinuXino (1,474) | 20 / 0 | 59 / 66 | 302 / 22 | 364 / 49 | no board | no board |
| **Clean, of 13** | 7 | 1 | 1 | 0 | 2 | 3 |

### Vias, track, time and memory

Vias / track in mm / seconds / peak MB. Boards a router left incomplete are in brackets: less copper there is no merit.

| Board | SwiftRoute | SwiftRoute DSN | fastroute | Freerouting | KiCadRoutingTools | trouting |
|---|---|---|---|---|---|---|
| Ferris Sweep | 13 / 2,836 / 17 / 217 | 12 / 2,850 / 13 / 122 | (8 / 2,999 / 75 / 880) | (17 / 2,945 / 305 / 1,392) | – | – |
| TOTEM | 63 / 6,244 / 36 / 169 | 83 / 6,099 / 37 / 166 | 58 / 6,503 / 58 / 1,505 | 101 / 6,445 / 86 / 1,246 | 224 / 6,305 / 78 / 645 | 177 / 6,036 / 634 / 1,901 |
| VESC 4 | 106 / 1,854 / 18 / 35 | 110 / 1,871 / 18 / 35 | 115 / 2,495 / 389 / 1,374 | (134 / 2,446 / 904 / 1,233) | – | 165 / 1,989 / 238 / 846 |
| moteus r5 | (122 / 1,549 / 208 / 297) | (125 / 1,443 / 139 / 231) | (113 / 1,706 / 300 / 1,321) | (126 / 1,766 / 904 / 1,214) | – | (172 / 1,469 / 209 / 2,912) |
| Lily58 Pro | 72 / 4,610 / 22 / 74 | 59 / 4,707 / 15 / 75 | 141 / 4,111 / 20 / 2,304 | 137 / 4,047 / 74 / 1,486 | 231 / 4,004 / 81 / 832 | 221 / 3,602 / 229 / 1,324 |
| Corne | (432 / 9,667 / 281 / 414) | (187 / 5,228 / 120 / 276) | (234 / 7,084 / 645 / 1,537) | (384 / 7,419 / 905 / 1,171) | – | – |
| Sofle RGB | 346 / 6,414 / 151 / 203 | 340 / 6,691 / 148 / 203 | (367 / 7,351 / 326 / 1,736) | 376 / 7,433 / 183 / 1,461 | 606 / 7,021 / 285 / 1,603 | – |
| USB Armory Mk II | (376 / 3,563 / 351 / 229) | (396 / 3,865 / 493 / 209) | (70 / 1,794 / 493 / 1,821) | (391 / 3,257 / 606 / 1,222) | – | 559 / 3,734 / 600 / 1,696 |
| Glasgow C3 | (294 / 4,171 / 380 / 196) | (378 / 4,032 / 513 / 283) | (203 / 4,071 / 600 / 1,022) | (262 / 2,867 / 605 / 1,377) | – | – |
| LumenPnP mainboard | 228 / 7,714 / 211 / 193 | 256 / 7,522 / 304 / 295 | (241 / 8,761 / 436 / 1,589) | 353 / 8,504 / 279 / 2,916 | – | – |
| HackRF One | 286 / 8,438 / 204 / 157 | 279 / 8,454 / 185 / 160 | (330 / 8,152 / 519 / 1,998) | 436 / 9,096 / 417 / 2,953 | – | – |
| LibreVNA | (403 / 8,492 / 441 / 620) | (373 / 8,621 / 561 / 617) | (466 / 8,886 / 583 / 2,596) | (501 / 8,558 / 606 / 1,264) | – | – |
| A64-OLinuXino | (874 / 13,086 / 414 / 306) | (887 / 12,640 / 549 / 268) | (506 / 6,735 / 601 / 1,497) | (782 / 6,101 / 606 / 1,181) | – | – |

### Rivals next to SwiftRoute

Totals over the boards that both connected in full, divided by SwiftRoute's.

| Router | Boards | Time | Processor time | Memory | Vias | Track |
|---|---|---|---|---|---|---|
| fastroute | 3 | 6.16× | 17.02× | 18.66× | 1.30× | 1.03× |
| Freerouting | 5 | 1.66× | 5.62× | 12.64× | 1.41× | 1.06× |
| KiCadRoutingTools | 3 | 2.13× | 2.07× | 6.92× | 2.21× | 1.00× |
| trouting | 3 | 14.53× | 33.42× | 14.66× | 2.34× | 0.91× |

### Electrical score, six generated boards

| Router | Over the limit | Voltage drop | Heat | Noise | Vias |
|---|---|---|---|---|---|
| SwiftRoute, told the currents | 6 of 440 | 0 | 0 | 1 | 546 |
| SwiftRoute | 80 of 440 | 18 | 28 | 7 | 433 |
| SwiftRoute DSN | 79 of 440 | 21 | 28 | 6 | 429 |
| fastroute | 104 of 440 | 21 | 33 | 5 | 567 |
| Freerouting | 117 of 440 | 22 | 36 | 7 | 611 |
| KiCadRoutingTools | 81 of 428 | 23 | 25 | 4 | 633 |
| trouting | 96 of 440 | 16 | 33 | 11 | 633 |

### What it shows

- SwiftRoute from KiCad finished 7 of 13 boards cleanly and wrote no rule errors on any.
- **trouting did better on two boards:** USB Armory Mk II (clean, SwiftRoute leaves 4 open) and moteus r5 (6 open against 8). It needs more vias, processor time and memory, and wrote nothing for eight boards.
- **fastroute left fewer open on LibreVNA** (7 against 13), with 63 errors.
- Without being told the currents, SwiftRoute's electrical score is no better than KiCadRoutingTools'.

### Read these numbers with care

- **SwiftRoute was improved on these boards while testing; the rivals were not.** At first try it had 4 of the 7 smallest boards clean, now 5.
- **Limits:** the seven smallest boards had 300 s and 1.5 GB. Rivals that failed or ran out got a second run with 900 s and 3 GB, and the better run counts. The six large boards had 600 s and 3 GB, once. SwiftRoute's runs are the 300 s and 600 s ones; with 900 s it left the same connections open on Corne and moteus r5.
- **DSN files can't carry KiCad's hole-clearance rule**, so routers that read them can't obey it. That explains many of the errors in those three columns.
- **Error counts have a ceiling.** KiCad stops at 199 or 499 of a kind, so high counts are minimums.
- **Time is approximate.** The computer was busy with other work. The ratios rest on 3 to 5 boards for each rival.
- **Ferris Sweep:** three connections between its two separate halves can't be routed and aren't counted.
- **Lily58 Pro, Sofle RGB, VESC 4 and A64-OLinuXino** predate some of KiCad 10's rules. The defaults that KiCad adds were set to the makers' values, for every router.
- **Electrical:** the six generated boards of 2026-12-24. The rivals' runs are from that day, SwiftRoute's are new.
