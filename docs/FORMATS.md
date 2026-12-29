# SwiftRoute file formats

Every file is line-based text. Words are separated by spaces, and `#` starts a comment. The first line names the format and its version; it says `swiftroute-…`. Files headed `wend-…`, the project's name until 2026-12-23, are read too, and the KiCad bridge still writes that so older programs can read its boards. Lengths are integer nanometres unless a line says mm.

| File | Written by | Read by |
|---|---|---|
| `BOARD.wb` and `BOARD.wb.json` | `swiftroute-kicad export` | `swiftroute route`, `swiftroute-kicad import/spice` |
| `BOARD.dsn` | your PCB program | `swiftroute import`, `swiftroute route` |
| `BOARD.extra.json` | `swiftroute extra`, then you | `swiftroute import`, `route`; `swiftroute-kicad export --elec`; `swiftroute-elec` ([EXTRA.md](EXTRA.md)) |
| `BOARD.wb.map` | `swiftroute import` | `swiftroute ses`, `route`, `resume`: names, units, vias, placement and kept copper for the way back |
| `OUT/routes.ses` | `swiftroute`, if the board came from a `.dsn` | your PCB program |
| `OUT/state.ws` | `swiftroute` | `swiftroute resume`, `show`, `check`, `export`, `metrics` |
| `OUT/routes.wr` | `swiftroute` | `swiftroute-kicad import` |
| `OUT/metrics.txt` | `swiftroute` | people, `swiftroute-kicad spice`, `spice-eval` |
| `OUT/report.txt` | `swiftroute` | people and agents |
| `OUT/ask.md` | `swiftroute`, when it pauses | the agent |
| `HINTS` | the agent | `swiftroute route/resume --hints` |
| `OUT/candidates.md`, `OUT/cand-N/` | `swiftroute candidates` | people, `spice-eval` |

## Board: `.wb`

Coordinates in the board file are local: nanometres from the corner of the board's bounding box. `origin` gives that corner in KiCad's coordinates. The bridge writes nets in this order: first the nets, then pads, then everything else.

```
swiftroute-board 1
origin X Y                    KiCad position of the local (0, 0)
area X0 Y0 X1 Y1              where copper may go: the board shrunk by the edge clearance
pitch P                       grid pitch (even)
grid X Y                      centre of cell (0, 0); the bridge sets it so most pads sit on cells
hole_clearance C              drill to drill
#copper_to_hole C             hole to other copper: a via with a thin ring keeps more than its clearance
#neck W                       the narrowest track, for the last bit into a fine pin and for nets that can't
                              get through at their class's width. Both are written as comments,
                              so that versions from before they were added still read the file
layer NAME h|v|any [plane]    copper layers, top to bottom; preferred direction; a plane takes vias only
class NAME width W clearance C via D DRILL [gap G] [priority P] [max_vias N]
      [noisy] [quiet] [pour] [layer_width LAYER W] [layer_cost LAYER PERCENT]
net ID NAME CLASS [pour]      IDs run 1, 2, 3…; a pour net is connected by a zone in KiCad, not routed
zone NET LAYER                NET has a zone on LAYER. A pad of a poured net that is on none
                              of its zone layers gets a short track and a via down to the zone
                              (plane fan-out); if every pad is on a zone layer, the net is skipped
pair P N                      a differential pair (N follows P at the class's gap)
group NAME TARGET TOL NET...  length matching: every member within TOL of the longest
                              (or of TARGET when TARGET > 0)
pad NET LAYERS X Y HW HH R CLR [ISLAND]
                              copper the net must connect to (a terminal)
item NET LAYERS X Y HW HH R CLR
                              fixed copper that need not be connected: kept tracks, pour pads,
                              thermal rings, net-tie bridges; NET 0 is a keepout for everyone
hole X Y R                    a drilled hole (pad or via drill)
guard LAYERS X Y HW HH         a pour's filled area: no track of another net on these layers;
                              vias may pass (the pour fills around them). The router alone
                              obeys it; it is not copper and the checker doesn't see it
elec NET SHORT LOUD SOFT VIAS   from the electrical spec (ELECTRICAL.md): how much the net's length
                              matters (0-90), how much noise it makes and minds (0-100), and how
                              many vias to put side by side
want NET W0 W1 ...            the width its current asks for, per layer
price NET P0 P1 ...           price of each layer for this net, in percent
height H0 H1 ...              height of each layer over ground
near L M D                    layers L and M (by number) are D apart
copper T0 T1 ...              thickness of each copper layer
gaps G0 G1 ...                insulation between each two layers
fill NET LAYER                a zone of NET covers most of LAYER
#er E0 E1 ...                 permittivity of each gap, and the solder mask's thickness and
#mask T E                     permittivity: for `swiftroute ohms` and the score of impedances
#plane LAYER                  a plane that a track's return current runs in; without any such line,
                              layers marked `plane` and those of `fill` count
#beside LAYER D               ground is poured on LAYER, D from its tracks
hum LAYERS X Y HW HH loud|soft LEVEL
                              fixed copper that makes or minds noise
keepout LAYERS X Y HW HH [novia]
                              no copper on these layers in the box; novia also bans vias
```

Every piece of copper is a **rounded rectangle**: the box `[X−HW, X+HW] × [Y−HH, Y+HH]` grown by `R`. A circle has `HW = HH = 0`. `LAYERS` is a bit mask where bit k is layer k. Bit 29 marks a drill and bit 30 marks a via barrel. `CLR` is the clearance that piece wants. Between two pieces the larger clearance applies.

Pads that share an `ISLAND` number are one terminal: they are already joined by kept copper, or they are the pieces of one pad. A pad that is not a rounded rectangle along the axes (turned, notched, a trapezoid) is written as rows: `pad` lines that lie on its copper, where tracks may end, and `item` lines of its net that cover all of it, which other nets keep clear of.

An opening in the solder mask is written as an `item` too: of the net whose pads it lays bare, or of net 0.

`BOARD.wb.json` holds what the bridge needs to go back to KiCad: the origin, layer names, net id to KiCad net name, the pour nets and the `--keep` policy.

## State: `.ws`

```
swiftroute-state 1
board PATH                    the .wb it routes
grid P X Y                    pitch and centre of cell (0, 0), if the run settled on another grid
narrow NET                    this net runs at the board's narrowest width
iter N                        negotiation iterations so far
best N                        fewest clashing nets seen
since N                       iterations since `best` improved
param KEY VALUE               router settings (seed, via_cost, wrong_dir, pres, …)
hint LINE                     a hint that keeps applying when resumed
net NAME STATUS [why…]        open, routed, failed, blocked, skipped, single
wire NAME i,j,l ...           a routed wire, one grid cell per step
locked NAME i,j,l ...         a wire an agent drew; never ripped up
hist c:v ...                  negotiation history cost per cell (sparse)
verdict ...                   the last verdict, for reading; `swiftroute` recomputes it and never trusts it
```

A cell is `i,j,l`: column, row and layer index. Its centre is at `grid + (i·pitch, j·pitch)` in local coordinates. In two consecutive cells of a wire, either the i,j step by at most 1 on the same layer, or i,j stay put and the layer changes, which is a through via.

## Routes: `.wr`

These are in KiCad's coordinates, in nanometres:

```
swiftroute-routes 1
seg NET_ID LAYER X1 Y1 X2 Y2 WIDTH
via NET_ID X Y DIAMETER DRILL
```

Straight and 45° runs are merged into single segments. Each segment lies inside the pieces the checker accepted, so it keeps the same clearances.

## Metrics: `metrics.txt`

```
swiftroute-metrics 1
pitch P
layer K NAME
net ID NAME class C len NM vias N width W L0:NM L1:NM ... status S
couple A B layer K length NM gap NM        two nets running side by side
pair P N skew NM                           differential pair length difference
group NAME target NM min NM max NM ok|out-of-tolerance   length-matching result (in report.txt)
total length NM vias N routed R of T
```

`swiftroute-kicad spice` reads these to estimate each net's R, L and C, and the coupling between neighbours.

## Hints

The agent writes one hint per line. NET is a net name or `#id`. A point P is a cell `i,j,L` or `@x,y,L` in KiCad millimetres. L is a layer index or name. A box is `i0,j0 i1,j1`.

```
lock NET P P ...              draw a wire through corner points: 45° first, then straight;
                              the same i,j on two layers is a via. It is checked against fixed
                              copper, then kept and never ripped up
through NET P ...             make NET pass these points, in order; the router fills the rest
block L|* i0,j0 i1,j1         no new copper in the box
avoid NET|* L|* i0,j0 i1,j1 COST   extra cost per cell (200–2000 is a useful range)
prefer NET|* L PERCENT        layer cost for NET, or every net (50 cheaper, 300 dearer)
vias NET PERCENT              via cost for NET
first NET ...                 route these first, in this order
skip NET                      leave NET unrouted (for a pour, or for later)
unlock NET                    forget NET's locked wires
rip NET                       reroute NET from scratch
set KEY VALUE                 seed, via_cost, wrong_dir, pres, pres_growth, hist_step,
                              iters, stall, noise_cost, rip_rounds, rip_victims,
                              incremental, local_iters, via_trim, trim_hist, trim_wrong,
                              shake, shake_victims, shake_work, room_cost
finish                        stop negotiating; legalise and keep what routes cleanly
```

`swiftroute` refuses a line it can't use and keeps going. The next `ask.md` lists every refused line with its reason. `lock`, `rip`, `unlock` and `finish` act once. The other hints are stored in the state and keep applying.
