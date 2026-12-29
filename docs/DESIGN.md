# SwiftRoute: design

## The shape of it

A small trusted core judges the result, and a larger untrusted program does the hard, heuristic work. The core is a *certificate checker*: the router hands over its copper, and a list of links that say how each net is joined. The checker believes neither.

| Part | Trusted? | What it does |
|---|---|---|
| `check/` | **Yes**, so it is small and exact | Clearance, placement and connectivity of a set of copper pieces |
| `router/` | No, except where noted below | Routing, hints, candidates, files |
| `bridge/` | Yes | KiCad geometry to rounded rectangles, and back |
| `router/src/dsn.rs` | Yes | Specctra DSN geometry to rounded rectangles, and back |
| `router/src/extra.rs` | For rules and holes, yes | The extra file: clearances, holes, and needs turned into widths and prices |
| KiCad DRC | Independent second opinion | Run after import |

## What the checker guarantees

Every piece of copper is a rounded rectangle on a set of layers, in integer nanometres. The checker's functions answer these questions, and no others:

- **`apart e f`**: the exact clearance test between two rounded rectangles: `(r₁ + r₂ + max(clr₁, clr₂))² ≤ dx² + dy²`. Here `dx` and `dy` are the gaps between the boxes, or 0 where the boxes overlap.
- **`fine e f`**: two pieces are fine together if they share no layer, or if they are of the same net and not both drills, or if they are apart. Holes keep hole clearance even within a net.
- **`placed area e`**: the piece lies inside the routing area, which is the board shrunk by the edge clearance. A piece must also have a net and be small enough that the arithmetic cannot overflow.
- **`clean area fixed routed`**: every routed piece is placed and fine with every fixed piece and every *other* routed piece.
- **`touch e f`**: the copper of two pieces meets.
- **Reached**: piece i can be reached from a root through a chain of touching pieces of the same net.
- **`lone items roots`**: the roots name pieces, and no two roots share a net.

`reach(items, roots, links)` takes the router's list of links as a hint. Every piece it marks really is reachable. A wrong or missing link can only make it say *not connected*, never *connected* falsely.

**Why believe the checker?**

- Its code was formally proved to compute exactly these definitions, to end, and never to panic. The proofs are kept outside this repository.
- `check/tests/spec.rs` states the definitions a second time, in the plainest way, and compares the two on millions of random and borderline inputs. Of 22 mistakes put into the checker on purpose, it caught all 22.
- `unsafe` code is forbidden in the whole project, and overflow stops the program rather than giving a wrong number.

`swiftroute`'s verdict calls these on the router's output:
- all fixed copper and all routed pieces go to `clean`;
- for each net, its pads and its routed pieces go to `reach`, rooted at the first pad;
- the net counts as connected only if every pad is marked.

**Clean** in a report means `clean` returned true, and **connected** means `reach` marked every pad.

What this does not cover:

- **The bridge's geometry is trusted.**
  - A pad at a rotation that isn't a multiple of 90° is exported as its bounding box. That is conservative.
  - A zone, arc or polygon becomes a set of rectangles that covers it.
  - A mistake here, such as a missed piece of copper, is invisible to the checker. That happened once during development: a net-tie bridge polygon was missing, and KiCad's DRC caught it. Running KiCad's DRC after import is part of the loop for this reason.
- **Translation to KiCad segments is trusted.** `export.rs` merges steps into segments that lie inside the checked pieces. The argument is in the code.
- **Touching counts as connected in the spec.** Copper that only grazes counts. KiCad also wants a track's end inside its pad, so the router only connects through cells whose centres are on the pad. The spec is looser than KiCad here.
- **No electrical claims.** Impedance, crosstalk and SPICE numbers are estimates for ranking.

## The router

The algorithms come from a literature pass. Sources are named where they matter.

- **Grid and geometry.**
  - A 3D grid: cells × copper layers.
  - Moves go to 8 neighbours. A track's centreline runs through cell centres, and a through via changes layer.
  - Legality against fixed copper is exact:
    - A cell is a disc of the track's radius.
    - A step is the box the checker will see, also grown by that radius. A 45° step is the square between its ends.
    - Both are tested with the same `apart` as the checker, once, when the maps are built.
  - Between nets, claims are per *victim* class: offsets where another class's track or via centre would be too close. So a wide power track and a thin signal each get exactly the spacing they need.
  - The grid's pitch and phase are chosen so that most pads' centrelines fall on cells.
- **Search.** A* with a radix queue. The lower bound is the octile distance to the nearest group of target cells, at each layer's own prices, plus the vias that leaving the layer (or being on one with no target) must cost. Costs are for:
  - wrong-direction moves (each layer has a preferred direction);
  - vias;
  - layer preferences;
  - crosstalk (noisy and quiet classes);
  - the agent's `avoid` boxes.
- **Multi-pin nets.** A Steiner tree is grown one pad at a time from the tree so far: maze routing to the nearest unconnected pad, as in Lee and Hightower style routers. This gives near-Steiner lengths without a separate Steiner solver. With more than 8 pads the search runs the other way, from the pad nearest to the tree back to it: spreading around all of a ground net's copper for each next pad took most of the time on boards without a ground pour (a board of 531 connections went from over 15 minutes to 15 s).
- **Negotiated congestion** (PathFinder, McMurchie and Ebeling 1995, and its descendants in FPGA and PCB routing):
  - Every net is routed allowing overlaps.
  - Overlapping cells get a *present* cost that grows each iteration (×1.2) and a *history* cost that accumulates (100 per iteration a cell stays shared, as much as a grid step; 30 settled about two nets fewer on BLDC over four seeds).
  - A routed net that clashes reroutes only its clashing wires and the wires that hang off them, then joins the pads left out to the rest of its tree, the way Freerouting reroutes connections rather than nets. A 49-pad rail no longer rebuilds from scratch each time one branch clashes. On BLDC that made iterations 1.5–2× faster with the same results (`--set incremental=0` restores whole-net rerouting).
  - The nets that still clash are rerouted, until none clash, 200 iterations pass, or 60 pass without a new best.
  - Negotiation need not end at its best: the iteration with the fewest nets clashing is kept and legalised. A slow price rise over many iterations settled far more than a fast one (BLDC: 36 nets clashing when the fast one stalled at iteration 25, 8–16 after 200 slow ones).
- **Legalisation.** If the negotiation stops with clashes, wires are given up one at a time until the rest is clean. Each step takes one clashing wire, plus any wire that grew from it, rather than a whole net. It picks the lowest-priority net first, then the cut that leaves the fewest pads unjoined, then the one that clears the most clashing cells. A cut net keeps its clean part: the report lists it as `partial`, and length matching skips it. Dropping whole nets, the old rule, emptied the big power nets first.
- **Repair.** Each net still missing pads tries again from the copper it kept, now with every cell another net claims as a wall, so whatever it finds clashes with nothing.
- **Rip-up repair.** A net still incomplete takes the cheapest way through other nets, at the full price of sharing so it crosses as few as it can. If none of those nets ranks higher, none is locked or a fan-out and there are at most 3, the stuck net and they negotiate among themselves for up to 30 iterations, every other net's copper a wall (`local_iters`; 0 instead refits them through free room only). Whatever still clashes is legalised as above. The change stays only if more pads end up joined, or as many with more nets complete; otherwise everything goes back. (Complete nets came first until 2026-12-24, and a supply net could lose 20 pads to finish a net of two.) This is the per-connection rip-up that Freerouting relies on, used here only as a finisher.
- **Via trimming.** Last, each complete net is routed again alone, every other net's copper a wall, with vias 4 times dearer (`via_trim`; 0 turns it off) and a wrong-direction charge of 5% (`trim_wrong`). The new copper stays only if it joins every pad, clashes with nothing, has fewer vias, and is at most twice as long plus 10 mm. A net that moves frees room for the next, so the pass repeats while it saves vias, up to 3 rounds. Fan-outs, pair members, length-matched nets and nets with waypoints are left alone.
- **Group moves (`shake`).** Trimming moves one net among walls and soon runs out of room. Here a net with vias, or one branch of it, may push through its neighbours at a price. It and the nets it ran into (at most 3, `shake_victims`) then negotiate among themselves, every other net a wall. The move stays only if all of them are whole and clean, with no more vias and a lower total price; otherwise it is undone, so the board stays as complete as it was. Each search has a budget, what the group could still save, and stops beyond it. There are 6 rounds (`shake`; 0 turns it off), with different prices for pushing through. In the first four the neighbours only go around the moved net, once each (`make_way`): that finds most of the gain in a fifth of the time. The last two negotiate. On BLDC this took about 190 vias down to about 160 in 20–40 s.
- **Tries.** `route --tries N` routes N seeds at once, one router per thread, and keeps the clean result with the fewest connections open, then nets open, vias, length. Seeds move BLDC by about ±3 nets, so the best of 4 is worth about 1–2 nets for 4 cores and 4× the memory.
- **Timing.** `report.txt` ends with `time PHASE MS ms` lines: negotiation (with iterations and ms each), legalisation, repair, rip-up, tuning and the checker. On BLDC negotiation is over 99% of it.
- Then any net the checker refuses is dropped and reported. The checker is the last word, not the router's own bookkeeping.
- **Differential pairs (`couple.rs`).** During negotiation the second net only gets a discount beside the first, so a pair never costs a board its last connections. Once the board is routed, each pair is laid again by one search for both nets:
  - A "pen" draws both tracks at the class's gap. A state is the first net's cell, one of eight headings and the side the partner is on, so 16 per cell. What each net pays from its pads to the pen, and what is still to go, is known exactly from its own distance map; leads that would cross pay for two vias.
  - The first net takes the pen's way. The partner then gets an ordinary search with the first as a wall, paying 2.5 times (`pair`, 150% on top) outside the lane. Both orders are tried. Right-angled corners cost extra, or a net squeezed between slanted neighbours comes out as a staircase of one-cell steps.
  - It may push through other nets, which then negotiate among themselves as in `shake`. The new pair stays only if every net is whole and clean and the total price falls. Pads closer than 1.5 mm, as in a connector that can be turned over, are joined singly.
  - Last, small bumps in the shorter net even out the lengths, down to about one grid step.
- **Length matching.** Serpentine U-bumps are added on straight runs of the shorter nets of a group, until they are within tolerance. Each bump is checked like any wire.
- **Plane fan-out.** A poured net's pad that is off its zone's layers gets a short track and a through via, placed before any signal and never ripped up. The checker checks this copper's clearance like any other. The checker can't see the zone itself, so such a net counts as done when each pad reaches one of its own vias through touching copper, each touch decided by the checker's `touch`. KiCad's zone fill and DRC check the rest of the way. The verdict line reports these nets separately.
- **Ways out of fine pins** (`router/src/escape.rs`). Between pins 0.4 mm apart a track fits on one line only, and often no grid point is on it. A pad with no usable cell, or none that leads anywhere, gets a stub: a short track off the grid.
  - It is found by a small search on points 0.02 mm apart around the pad's centre. It ends on a cell from which the net can reach a via or 6 mm² of its layer.
  - It has the net's width if that fits. If not it is narrower, down to the `#neck` line in the board file, or else to the narrowest class on the board. A pad narrower than the track gets a stub of the pad's width, as a person would draw it.
  - All stubs are chosen before routing. One that would shut in a neighbour is refused and the next best tried. Pins still without a way out go first in another round, 12 at most.
  - Stubs are walls to other nets, and the checker sees them like any other copper. Slanted ones are checked as boxes of 0.02 mm at most.
- **Narrow nets.** If fixed copper and the edge cut a net's pads off from each other at its class's width, the router looks again at the board's narrowest width (`#neck`): first on the same grid, then on half the pitch, then on the other finer grids it knows. It starts over on the first grid that lets all of these nets through, or else the one that helps most. Only nets that gain are narrowed, and never one with a wanted width from the electrical spec or one of a pair.
- **Huge grids.** Above 6 million cells a round takes so long that a run ends before its nets agree. If half of the tightest track plus clearance is at least 1.5 times the board file's pitch, the first run uses that instead. On A64-OLinuXino (6 layers, 414 nets, 10 minutes) this left 18 connections open instead of 106. On three others the results were about even, and the coarser runs shorter. For the same reason a few nets that need a narrower track don't move a large board to a finer grid.
- **Again.** If nets are left open, `route` makes up to three more runs and keeps the one with the fewest connections open (`--again N`; 0 turns it off).
  - With three connections or fewer to go it takes another seed on the same grid. On BLDC, 7 of 12 seeds finish the board, so a second and third seed are a good bet.
  - With more to go it takes another grid. Whether tracks fit side by side depends on the pitch, above all beside a turned chip. It tries a quarter and a half of the tightest width + clearance, and √2 of the quarter for slanted tracks.
- **Nets with a lost pad.** A pad that nothing leads to no longer costs the whole net: the other pads are joined, and the report says `partial`.
- **Thermal room.** Through-hole pads of poured nets get a reserved ring for their spokes, so routing doesn't starve their thermal reliefs. This was found by KiCad's DRC on the test board.

Not done yet:
- BGA escape by network flow;
- any-angle or post-route smoothing beyond 45°;
- blind and buried vias;
- per-layer clearances.

## Collaboration: why pause and exit

SwiftRoute has no UI, so it pauses by *exiting* with status 3. It leaves:
- `state.ws`: all it needs to resume, including the negotiation history;
- `ask.md`: why it stopped, the worst nets with maps of their surroundings, the nets they clash with, and the hint grammar.

The agent, an LLM or a person, answers with a hint file, and `swiftroute resume` carries on.

- **Why exit instead of a protocol:** the agent can take minutes and run other tools in between, and every step leaves files to inspect.
- **Why hints and not edits:** hints *steer*, and the checker still judges.
  - A locked wire is checked against fixed copper when accepted.
  - The whole board is checked by the checker at the end.
  - A bad hint is refused with a reason that goes into the next `ask.md`. It never aborts the run.
- **Where an agent beats the rules:** the global choices that local search gets wrong:
  - which side of a wall a bus should pass;
  - which layer a group of nets should own;
  - routing order;
  - a path for an electrically important net.

## Candidates

`swiftroute candidates` routes variants: seeds, via costs, and swapped preferred directions. Each gets a score vector: unrouted nets, length, vias, coupled length between nets, and pair skew. It keeps:

1. the Pareto front: variants no other variant beats on every score;
2. of those, a greedy max-min diverse subset by the Jaccard distance between the cells they use. Variants closer than 5% count as one.
3. at most `--keep` (3) of them.

So the user sees a few real alternatives, not dozens of near-copies.

`swiftroute-kicad spice-eval` then estimates each candidate's parasitics:
- **R:** ρ·l / (w·t).
- **L and C per length:** from Z₀ and ε_eff. Hammerstad–Jensen is used for microstrip on outer layers, a stripline formula for inner layers, with copper thickness and dielectric read from the board's stackup.
- **Vias:** about 0.6 nH and 0.3 pF each.
- **Coupling:** a coefficient of about 1/(1 + (s/h)²) over the shared length.

It runs ngspice step responses for delay on the longest nets and crosstalk on the most coupled pairs. These numbers rank candidates against each other. They are not sign-off values.
