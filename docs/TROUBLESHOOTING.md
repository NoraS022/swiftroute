# When something goes wrong

## Setting up

| What you see | Why, and what to do |
|---|---|
| `no Python with KiCad's module, pcbnew` | No Python it tried is KiCad's. Set `KICAD_PYTHON` to one that is. On most Linux distributions the system `python3` has the module once KiCad is installed. With Flatpak or AppImage, use the Python inside it. |
| Every net gets 0.2 mm tracks, or the wrong rules | The `.kicad_pro` wasn't beside the `.kicad_pcb`. Net classes are in it. Copy both, with the same name. The same goes for writing a DSN file from KiCad. |

## Routing

| What you see | Why, and what to do |
|---|---|
| Exit status 3 and an `ask.md` | Not an error: it is stuck and asks. Answer with hints, or run with `--pause never`. |
| Exit status 4, a few nets left | Normal on a dense board. Close them with `swiftroute edit` ([DESK.md](DESK.md)), not with a new run. |
| Pins of a fine chip stay open | From DSN, give `--neck 0.127` or what your board house allows, so that a track may be narrower on its last bit. From KiCad the project's minimum track width is used; if that is as wide as the tracks, lower it or give `--neck`. |
| `narrowed N nets` in the report | Fixed copper or the board's edge left them no way through at their class's width, so all of their track has the project's minimum width. If one of them carries real current, put it in the electrical spec: it then keeps its width and stays open instead. |
| The same nets fail with every seed | Usually placement. Look at them with `swiftroute look --net`, then move a part or swap two pins. |
| Many nets fail on a 4-layer board with two planes | There may be too few layers for signals. See the table of planes in [GUIDE.md](GUIDE.md#1-tell-it-what-the-board-needs). |
| It takes minutes | Expected above about 100 nets. If you can't wait, say so with `--time 120` rather than stopping it: it then keeps time to clean up and check. For a quick, weaker look: `--set iters=40 --set pres_growth=150 --set stall=8`. |
| It runs out of memory with `--tries` | Each try needs its own share. Run the seeds one after another with `--set seed=N`. |
| A hint did nothing | A net that is already routed stays: add `rip NET`. Refused hints are listed in the next `ask.md`, so use `--pause always` to see them. |
| Exit status 2, or `NOT CLEAN` | The checker refused the copper. That is a bug in SwiftRoute: keep the files and report it. |

## Editing

| What you see | Why, and what to do |
|---|---|
| `NO ...` | That edit changed nothing. The line says what is in the way and how far to move. |
| `PART` | `auto` joined some of the nets you named and left the rest open. |
| `group at line N undone` | One line of the group failed, so none of it was kept. |
| `edit` waits | Another process is editing the same `ROUTES.wr`. If none is, a stopped run left the directory `ROUTES.wr.lock`: delete it. |
| A layer marked `(plane)` refuses tracks | It takes vias only. Export again with `--route-planes` to open it. |

## Back in KiCad

| What DRC says | Why, and what to do |
|---|---|
| `starved_thermal` | A poured pad has fewer spokes than the rule asks for. Export with `--thermal roomy`, or accept fewer spokes for pads that have their own via to a plane. |
| Unconnected items on ground | Tracks cut the pour into islands. Add outer pours *before* the export and use `--trust-zones planes`, or keep a plane whole with `--plane-only`. |
| Clearance, short or hole errors, from KiCad | SwiftRoute's checker and KiCad disagree, which is a bug in the bridge. Report it. `tools/bridge_test.py BOARD.kicad_pcb` tells whether a pad is the cause. |
| Shorts or solder-mask bridges, from DSN | KiCad leaves copper text, copper drawings and mask openings out of DSN files, so no router can see them. Use the bridge, or draw a keepout over them first. |
| Library or silkscreen warnings | They come from the board, not from the routing. |

## The electrical score

| What you see | Why, and what to do |
|---|---|
| `NOT JOINED`, 10 × the limit | The net is open, so all its checks count as failed. Close it first. |
| `source or load pads not found` | The spec names a pad the board doesn't have. Pads are written `U1.4`. |
| Far too hot, or a large drop | Check the spec's current first. If it is right, widen the net or add a second track ([GUIDE.md](GUIDE.md#5-judge-it-electrically)). |
| Power nets worse after `tidy` | The board was exported without a spec, so `tidy` took parallel copper for useless copper. Export with `--elec`: nets with a current are then left alone. |
| The `.wb` and KiCad's file score differently | The light version draws the ground pours itself, approximately. KiCad's file is the better source. |
