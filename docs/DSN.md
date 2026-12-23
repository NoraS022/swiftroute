# Working with any PCB program: Specctra DSN and SES

Most PCB programs can hand a board to a router as a Specctra design file (`.dsn`) and read the result back as a session file (`.ses`). SwiftRoute does both by itself: no KiCad, no Python.

```
swiftroute route board.dsn --out r --pause never          # writes r/routes.ses, among the rest
```

Then import `r/routes.ses` in your PCB program, refill its copper pours, and run its design rule check.

Try it with `examples/tiny.dsn`.

## Where the commands are

| Program | Out | Back |
|---|---|---|
| KiCad | PCB editor: File > Export > Specctra DSN | File > Import > Specctra Session |
| pcb-rnd | File > Export > Specctra DSN | File > Import autorouted dsn/ses file |
| Others (DipTrace, Target 3001!, EAGLE and more) | look for "Specctra", "DSN" or "external autorouter" | look for "SES" or "session" |

**Tested:** files from KiCad 10 only, both ways. `examples/tiny.dsn` was written by hand in the style of other programs (mils, a power layer, blanks in names). If your program's file isn't read, or the session isn't accepted, please report it with the file.

## The same in steps

`swiftroute route board.dsn` does the first two. The steps apart are for finishing by hand:

```
swiftroute import board.dsn board.wb                      # also writes board.wb.map, for the way back
swiftroute route board.wb --out r --pause never
swiftroute look board.wb r/routes.wr                      # AGENTS.md
swiftroute edit board.wb r/routes.wr edits.txt
swiftroute ses board.wb r/routes.wr done.ses              # after edits: make the session again
```

Coordinates in SwiftRoute are the DSN's, but with y pointing down.

## Options

For `import`, and for `route` when it is given a `.dsn`:

| Option | Meaning | Default |
|---|---|---|
| `--edge MM` | copper to the board's edge | 0.3, or the board's clearance if larger |
| `--hole-clearance MM` | drill to drill | 0.25 |
| `--keep pours\|all\|none` | loose copper that stays: that of nets with a plane, all, or none. Locked copper always stays | `pours` |
| `--route-planes` | let tracks run on inner layers that a plane covers | off |
| `--plane-only LAYER` | with `--route-planes`: but not on this one. Repeatable | |
| `--trust-zones all\|planes` | with `planes`, only inner planes join a net's pads; pads on outer pours still get a via | `all` |
| `--guard-pours auto\|none` | keep tracks from cutting pours in two, except the largest (ground) | `auto` |
| `--thermal pth\|none` | leave room for spokes around drilled pads in outer pours | `pth` |
| `--pitch MM` | the router's grid | chosen from the pads |

**Set `--edge` to your board's own rule.** DSN has no place for it.

## What DSN doesn't carry

| Missing | What SwiftRoute does |
|---|---|
| Copper to edge, hole to hole | the two options above |
| Sizes of pad holes | takes the hole to be as large as its pad, which is safe |
| Via drills | reads them from names like `Via[0-3]_600:300_um` or from a `(hole ...)`, else half the via |
| How pours are filled | trusts a plane over most of the board to join every pad of its net on that layer; a smaller one joins the pads it overlaps. Your program's fill has the last word |
| Layer stack, currents, noise | nothing: for an electrical spec ([ELECTRICAL.md](ELECTRICAL.md)) use the KiCad bridge |

**On a board without a solid ground layer**, tracks can cut an outer pour into pieces, and a pad may end up on a piece of its own. SwiftRoute can't see that; your program's rule check can. It happened to 1 ground pad on a two-layer test board of 72 parts. Join it with a via or a short track.

With KiCad, prefer the bridge ([GUIDE.md](GUIDE.md)): it reads the filled pours, the edge rule and the drills from the board itself.

## Not supported

- Blind and buried vias. A class needs a via through all layers.
- Filled wires (`(wire (polygon ...))`) stay as obstacles, but can't be written back unless locked; a note says so.
- Clearances by pair of classes (`class_class`) and region rules are ignored.
- Tracks end on the pad's copper, on SwiftRoute's grid, not always at the pad's exact centre.
