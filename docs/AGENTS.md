# The agent's desk

For a model that finishes or improves a routed board. No KiCad: it works on two small text files, `BOARD.wb` (the board, never changed) and `ROUTES.wr` (the copper). `swiftroute look` shows, `swiftroute edit` changes. Both take milliseconds and 12 MB; an `auto` takes 60 to 350 MB for the seconds it runs.

## Look

```
swiftroute look BOARD.wb ROUTES.wr                                  what is still open, as text
swiftroute look BOARD.wb ROUTES.wr --png all.png                    the whole board, all layers in one
swiftroute look BOARD.wb ROUTES.wr --net SDA --png sda.png          one panel a layer, for that net
          --box X0,Y0,X1,Y1    only this window (mm)          --list    pads and copper in it, as coordinates
```

All coordinates are KiCad's millimetres: x to the right, y **down**. Layers are F, In1, In2, ..., B.

**With `--net`, two things tell you most:**

1. The line `ways out of U1.22: via 36,9.325 if EXT_MOSI, T_FET move`. A net that won't join is usually boxed in at a pad, and this says who boxes it in.
2. The picture:

| Colour | Meaning |
|---|---|
| white | a track of this net may run here: any line that stays on white is legal |
| pale green | a via fits here too |
| grey | neither |
| magenta | the net's pads; dashes: what is still to join |
| dark green | the net's own copper |
| other colours | other nets' tracks, with names; grey rings are vias, ochre is pads |

Use the picture for *which way*, and `--list` for *exact numbers*. Windows of 3 to 5 mm read to about 0.02 mm. Above 15 mm a picture only shows the lie of the land.

## Edit

Write all the edits you have in mind to one file, and send them together:

```
{ # a group: all of it or nothing
del V_13V SDA                          take up whole nets; box=X0,Y0,X1,Y1 only what is inside; at=X,Y one piece
auto SCL V_13V SDA                     route these together, around everything else
}
reroute CLK DATA                       del and auto in one; undone if they don't all come back
auto RST push=6                        join RST; up to 6 nets near it may move out of the way
wire CS U1.4 F 12.5,30 14,31.5 B 14,40 F U2.7      draw it: points, and a layer name where it changes
via GND 12,30 13,30        width VBUS 0.8 box=X0,Y0,X1,Y1        tidy *   (copper that no pad needs)
```

- A point is `x,y` or a pad (`U1.4`). `wire` puts a via wherever the layer changes, and `w=0.3` sets a width.
- `auto` and `reroute` also take `layers=F,B`, `by=x,y` (pass here), `box=`, `w=`, `keep=NET,NET` (these must not move) and `limit=SECONDS` (10 for each net). `auto *` takes every open net.
- `--dry` tries the edits and changes nothing.
- **`--rivals`** takes each group in the file as a plan of its own, all from the same start, says in a line how each did, and applies the best (fewest open nets, then fewest vias). `--threads 4` runs four at a time. **This is the way to search**: write 10 to 30 plans, read which nets blocked them, write the next file. Without it, groups build on one another in order.
- `--net N --box ... --png F` after an edit gives the picture of the result in the same call.

**Replies.** `ok`. Or `NO` with what is in the way, where, the gap, the gap it needs, and which way to move how far; that line changed nothing. Or `PART`: an `auto` that kept the nets it joined and left the others open. A group reports every bad line, not only the first. The last lines say what is still open. Each new piece passes the checker's clearance test before it is saved.

**Limits worth knowing**
- `auto` runs on the board's grid. `wire` doesn't, so it fits through gaps that `auto` can't.
- Slanted tracks need up to 0.02 mm more room than they should. In the tightest gap, go straight.
- A layer marked `(plane)` takes vias only. If it has old tracks, their nets can't be taken up.

## How to go about it

1. `auto * push=5`, once. Then `tidy *`: the room it frees has let nets through that were stuck before.
2. For each net left, `look --net` around the pad with the worst `ways out`, 4 to 5 mm wide, with `--png` and `--list`.
3. Write one group: `del` the 3 to 7 nets that share that pocket, then one `auto` line with all of them. They negotiate, which beats any order. Leave out long nets and nets with many pads.
4. Better: write a dozen such groups that differ in which nets move, and send them with `--rivals`. For the next file, add the nets that the replies name as crossed or clashing. Changing the order of the nets does nothing.
5. If `auto` can't, draw the hard centimetre with `wire`, and let `auto` do the rest of the same group.
6. `swiftroute verify` at the end.

Don't work one edit at a time. A move often breaks something that the next one mends, and only a group keeps the board whole in between.

**Several agents.** They may share one `ROUTES.wr`: edits take turns, and each is checked against the board as it is by then. Divide the work by region. An edit holds the file while it runs, so send long searches with `--dry`, or give each agent a copy and keep the best.

## What this is based on

Four agents got the same unfinished board (Agent Bud, 6 layers, 5 nets that the router and `auto` couldn't close) and 24 calls each. One run each, and they differed in effort too, so read it as experience, not statistics.

| Interface | Open at the end | Vias (652 at the start) | Time | How |
|---|---|---|---|---|
| Text only, bulk | **1** | 616 | 33 min | 25 to 35 plans a file, about 100 in all, each built from the last replies |
| Pictures, bulk | 2 | 656 | 18 min | few plans, the hard parts drawn by hand |
| Pictures, bulk, no `auto` | 3 | **634** | 14 min | all drawn by hand |
| Pictures, one edit a call | 5 | 652 | 9 min | whatever it closed opened something else |

- **Bulk decides.** Many plans a call beat few, and single edits got nowhere.
- **Text carries the search.** `crosses NET (layer at x,y)` and `ways out` name the nets for the next plan. That can be done without a picture.
- **Pictures carry the drawing.** They show which way to go when `auto` can't, as on the BLDC board, where one look at a pin gave the plan that closed the last net at the first attempt.

The agents' complaints shaped the tool as it is now: ways out in words, pads in `--list`, `--rivals`, `reroute`, all errors of a group at once, `del` that cuts at the box, and `tidy`. With those, the picture agent's board was finished with one more edit of 1.2 s: 131 of 131 nets, 579 vias.
