# When something goes wrong

## Setting up

| What you see | Why, and what to do |
|---|---|
| `No module named 'pcbnew'` | This Python isn't KiCad's. On most Linux distributions the system `python3` has the module once KiCad is installed. With Flatpak or AppImage, use the Python inside it. |
| Every net gets 0.2 mm tracks, or the wrong rules | The `.kicad_pro` wasn't beside the `.kicad_pcb`. Net classes are in it. Copy both, with the same name. |
| `bazel` can't find `rattle` | The verified build looks for `../rattle/rattle`. Change the path in `MODULE.bazel`. |

## Routing

| What you see | Why, and what to do |
|---|---|
| Exit status 3 and an `ask.md` | Not an error: it is stuck and asks. Answer with hints, or run with `--pause never`. |
| Exit status 4, a few nets left | Normal on a dense board. Close them with `wend edit` ([AGENTS.md](AGENTS.md)), not with a new run. |
| The same nets fail with every seed | Usually placement. Look at them with `wend look --net`, then move a part or swap two pins. |
| Many nets fail on a 4-layer board with two planes | There may be too few layers for signals. See the table of planes in [GUIDE.md](GUIDE.md#1-tell-it-what-the-board-needs). |
| It takes minutes | Expected above about 100 nets. For a quick, weaker look: `--set iters=40 --set pres_growth=150 --set stall=8`. |
| It runs out of memory with `--tries` | Each try needs its own share. Run the seeds one after another with `--set seed=N`. |
| A hint did nothing | A net that is already routed stays: add `rip NET`. Refused hints are listed in the next `ask.md`, so use `--pause always` to see them. |
| Exit status 2, or `NOT CLEAN` | The checker refused the copper. That is a bug in wend: keep the files and report it. |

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
| Clearance or hole errors | wend's checker and KiCad disagree, which is a bug in the bridge. Report it. |
| Library or silkscreen warnings | They come from the board, not from the routing. |

## The electrical score

| What you see | Why, and what to do |
|---|---|
| `NOT JOINED`, 10 × the limit | The net is open, so all its checks count as failed. Close it first. |
| `source or load pads not found` | The spec names a pad the board doesn't have. Pads are written `U1.4`. |
| Far too hot, or a large drop | Check the spec's current first. If it is right, widen the net or add a second track ([GUIDE.md](GUIDE.md#5-judge-it-electrically)). |
| Power nets worse after `tidy` | The board was exported without a spec, so `tidy` took parallel copper for useless copper. Export with `--elec`: nets with a current are then left alone. |
| The `.wb` and KiCad's file score differently | The light version draws the ground pours itself, approximately. KiCad's file is the better source. |
