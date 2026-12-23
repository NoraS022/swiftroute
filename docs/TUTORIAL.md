# Tutorial: a first board in ten minutes

This routes the small board in `examples/tiny.wb`, looks at it, changes it by hand and steers the router. It needs only the `swiftroute` program ([INSTALL.md](INSTALL.md)), not KiCad. The last section does the same with a KiCad board.

The board is 10 × 8 mm with two layers and four nets: a differential pair (`D_P`, `D_N`), a power net (`VIN`) and a signal with three pads (`SIG`), one of them on the back. A keepout and a hole are in the way.

## 1. Route

```
$ mkdir first && cd first && cp ../examples/tiny.wb .
$ swiftroute route tiny.wb --out r
clearance clean connected 4 of 4 roots ok items 27
length 34.038 mm, 1 vias
done: every net routed; outputs in r/
```

*Clearance clean* and *connected 4 of 4* are the checker's verdict, not the router's opinion of itself. `r/` now holds:

| File | What |
|---|---|
| `routes.wr` | the tracks and vias |
| `report.txt` | the verdict, what was done, and where the time went |
| `metrics.txt` | length, vias and neighbours of each net |
| `state.ws` | everything needed to go on from here |

## 2. Look

```
$ swiftroute look tiny.wb r/routes.wr --net SIG --png sig.png
```

![One panel for each layer. Where SIG may run is white and green](img/tiny-sig.png)

One panel for each layer, seen from one net's side. On **white** its track may run, on **green** a via fits too, and **grey** is forbidden. Its own copper is dark green and its pads magenta. Coordinates are KiCad's millimetres, with y pointing down.

## 3. Change it by hand

Say the via should sit further left. Write the edits to `edits.txt`:

```
{
del SIG
wire SIG 101.05,51.25 F 108.65,51.25
wire SIG 103,51.25 B 103,55 104.65,56.65 105.05,56.65
via SIG 103,51.25
}
```

```
$ cp r/routes.wr mine.wr
$ swiftroute edit tiny.wb mine.wr edits.txt
ok 2: 4 pieces
4 done, 0 refused; 1 vias; 0 nets still to join
```

The braces make it a group: all of it happens, or none.

**Now try something illegal**, a track straight across the pair:

```
$ echo 'wire SIG F 101.05,51.25 108.65,53.05' | swiftroute edit tiny.wb mine.wr -
NO 1: F 101.05,51.25>108.65,53.05: track D_P on F at 108.437,53.062: gap 0.000, needs 0.150; move 0.284 up
      ...
0 done, 1 refused; 1 vias; 0 nets still to join
```

Nothing was changed. The reply names what is in the way, where, and which way to move. To let SwiftRoute find the path, write `reroute SIG`, or `auto SIG` for a net that is open.

```
$ swiftroute verify tiny.wb mine.wr
clearance clean, 22 pieces
0 nets still to join
```

## 4. Steer the router

Instead of drawing copper you can give the router hints and let it work round them. `--pause always` makes it stop and ask; by default it asks only when stuck.

```
$ swiftroute route tiny.wb --out p1 --pause always
paused: read p1/ask.md, write hints, then `swiftroute resume p1/state.ws --hints FILE`
$ printf 'rip SIG\nthrough SIG @103,53.9,B.Cu\n' > hints.txt
$ swiftroute resume p1/state.ws --hints hints.txt --out p2
done: every net routed; outputs in p2/
```

SIG now passes (103, 53.9) on the back. `rip` is needed because SIG was already routed: other hints don't move a finished net.

**Edits or hints?** Use hints to steer a board that isn't routed yet. Use edits to finish or improve one that is.

## 5. A real board, from KiCad and back

Place the parts and set the net classes in KiCad first. Then, always on a copy:

```bash
B="python3 /path/to/swiftroute/bridge/kicad_bridge.py"
mkdir work && cp BOARD.kicad_pcb work/board.kicad_pcb && cp BOARD.kicad_pro work/board.kicad_pro
cd work
$B export board.kicad_pcb board.wb
swiftroute route board.wb --out r --pause never
$B import board.kicad_pcb r/routes.wr routed.kicad_pcb --map board.wb.json
cp board.kicad_pro routed.kicad_pro
$B drc routed.kicad_pcb
```

Open `routed.kicad_pcb` in KiCad. The `.kicad_pro` must be beside the board each time, because the net classes and rules are in it.

## Where next

- [GUIDE.md](GUIDE.md): the steps that make the biggest difference on a real board. Read it before anything over about 50 nets.
- [ELECTRICAL.md](ELECTRICAL.md): tell the router about currents and noise. Needed for any board with power on it.
- [AGENTS.md](AGENTS.md): the desk in full, for agents and for people.
- [COMMANDS.md](COMMANDS.md): every command and option.
