# Commands

The commands are in `bin/`, and find the rest of the project from there. These variables override what they find:

| Variable | Names |
|---|---|
| `SWIFTROUTE_BIN` | the compiled router; otherwise `target/release/swiftroute`, built on first use |
| `KICAD_PYTHON` | a Python that has KiCad's module, `pcbnew` |
| `KICAD_CLI` | KiCad's `kicad-cli` |

`swiftroute docs [PAGE]` prints the manual, and `swiftroute --version` the version. `swiftroute` needs no KiCad, and reads Specctra DSN by itself. The bridge needs KiCad. Files are described in [FORMATS.md](FORMATS.md).

## Exit status of `swiftroute`

| | `route`, `resume` | `edit` | `verify` |
|---|---|---|---|
| 0 | every net routed and the checker accepts it | every edit done | clean, every net joined |
| 1 | error: bad file or option | same | same |
| 2 | the checker refused the routing | | not clean |
| 3 | paused: read `ask.md` | | |
| 4 | some nets unrouted, the rest clean | some edits refused | clean, but nets are open |

A net whose pads lie on separate boards in one file is routed on each of them. It still counts as open (status 4), and `report.txt` calls it `apart`.

`edit` can end with 0 while nets are open, for instance after a `del`. Use `verify` for that question.

## Routing

```
swiftroute route BOARD.wb|BOARD.dsn [--out DIR] [--hints FILE] [--pause stuck|always|never] [--time S] [--pitch MM] [--tries N] [--again N] [--set KEY=N]...
swiftroute resume STATE.ws [--out DIR] [--hints FILE] [--pause ...] [--set KEY=N]...
swiftroute candidates BOARD.wb|STATE.ws [--out DIR] [--tries N] [--keep K] [--hints FILE]
```

| Option | Meaning | Default |
|---|---|---|
| `--out DIR` | where the results go | `out` |
| `--pause` | when to stop and ask: `stuck`, `always` or `never` | `stuck` |
| `--hints FILE` | hints for the router ([FORMATS.md](FORMATS.md#hints)) | none |
| `--time S` | stop after about S seconds with the best result so far. Each stage gets a share of the time, so give what you can spare at once. With it, two runs may differ. The first pass is always finished: allow half a minute for a board of 400 nets | no limit |
| `--pitch MM` | another grid pitch than the board file's; stays on it | the file's |
| `--again N` | while nets are left open, up to N more runs one after another, each on another seed or grid; keeps the best. Not with `--tries`, a pause, or hints that name places | 3 for `route` |
| `--tries N` | N seeds at once, one thread and one share of memory each; keeps the best | 1 for `route` |
| `--keep K` | most candidates to keep | 3 |
| `--set KEY=N` | a setting from the table below; repeatable | |

`candidates` varies the via cost by itself, around lower values than `route` uses, so its boards tend to have more vias than a plain `route`.

### Settings

They are tuned together. Change one only against a measurement.

| Key | Default | What it does |
|---|---|---|
| `seed` | 1 | another seed is another, equally good attempt |
| `via_cost` | 3200 | price of a via; a grid step is 100. Higher: fewer vias, longer tracks |
| `wrong_dir` | 60 | surcharge in percent for running against a layer's direction |
| `iters`, `stall` | 200, 60 | most rounds of negotiation; rounds without progress before stopping |
| `pres`, `pres_growth` | 50, 120 | price in percent of sharing room with another net, and its growth each round |
| `hist_step` | 100 | how much a contested cell's price goes up each round, for good |
| `rip_rounds`, `rip_victims`, `local_iters` | 3, 3, 30 | repair: rounds, nets that may be moved for one stuck net, rounds among them |
| `via_trim`, `trim_wrong`, `trim_hist` | 4, 5, 1 | via trimming afterwards: how much dearer vias are (0 is off), direction surcharge, use history |
| `pair` | 150 | differential pairs: the price, in percent of its length, of track that runs apart from its partner. 0 leaves pairs as the negotiation laid them |
| `shake`, `shake_victims` | 6, 3 | rounds of group moves that save vias (0 is off), and nets moved together |
| `shake_work` | 600 | the most work those moves may do, in millions of cells looked at (roughly 80 s) |
| `noise_cost`, `room_cost` | 100, 100 | weight of the electrical spec's noise, and of room for wide tracks |
| `incremental` | 1 | reroute only the wires that clash; 0 reroutes the whole net |

## Specctra DSN and SES

```
swiftroute import BOARD.dsn [BOARD.wb] [--keep pours|all|none] [--edge MM] [--pitch MM] [--hole-clearance MM] [--copper-to-hole MM] [--neck MM]
            [--route-planes [--plane-only LAYER]...] [--trust-zones all|planes] [--thermal pth|none] [--guard-pours auto|none]
            [--extra FILE]
swiftroute extra BOARD.dsn [OUT.json]
swiftroute ses BOARD.wb ROUTES.wr [OUT.ses]
```

`route` takes the same options when it is given a `.dsn`, and then also writes `routes.ses`. So do `resume` and `candidates` for a board that came from one. `extra` writes an empty form for what DSN can't say, by default `BOARD.extra.json`, and never over an existing file; `--extra` takes it back filled in ([EXTRA.md](EXTRA.md)). Explained in [DSN.md](DSN.md).

## Looking and editing

```
swiftroute look BOARD.wb ROUTES.wr [--net N] [--box X0,Y0,X1,Y1] [--png FILE] [--px N] [--list]
swiftroute edit BOARD.wb ROUTES.wr EDITS|- [--dry] [--rivals [--threads N]] [any option of look]
swiftroute verify BOARD.wb ROUTES.wr
```

`edit` changes `ROUTES.wr` in place, so copy it first if you may want it back. `-` reads the edits from standard input. `--px` is the picture's longer side, 300 to 4000 (1400). The edit language is in [DESK.md](DESK.md#edit).

## Impedance

```
swiftroute ohms BOARD.wb|- OHMS... | OHMS/GAP... | OHMS/GAP~PITCH... | WIDTH@LAYER... | WIDTH/GAP@LAYER...
```

Track widths for an impedance, or the impedance of a width, all in mm: [ELECTRICAL.md](ELECTRICAL.md#impedance-swiftroute-ohms). It reads the layer stack from the board file, or from standard input for `-`. With `~PITCH` the pair's middles lie whole cells apart. To route with an impedance, put `ohms` in the spec ([EXTRA.md](EXTRA.md#impedance)).

## Working on a saved state

```
swiftroute check STATE.ws                 the checker's verdict, worked out again
swiftroute show STATE.ws [--layer L] [--box i0,j0 i1,j1] [--net NET]      a text map; the box is in grid cells
swiftroute export STATE.ws                routes for KiCad, to standard output
swiftroute metrics STATE.ws               lengths, vias and neighbours, to standard output
```

## The bridge: `swiftroute-kicad`

```
export BOARD.kicad_pcb OUT.wb [options]
import BOARD.kicad_pcb ROUTES.wr OUT.kicad_pcb [--map OUT.wb.json] [--no-fill] [--ground NET]
drc BOARD.kicad_pcb [--json FILE]
spice METRICS.txt OUT.lib --board BOARD.kicad_pcb --map OUT.wb.json
spice-eval CAND_DIR... --board BOARD.kicad_pcb --map OUT.wb.json [--top N]
```

`export` reads track, clearance and via sizes from the project's net classes. What a class leaves out comes from Default, and nothing goes below the board's minimums. From the board's custom rules (`.kicad_dru`) it takes track widths and clearances for whole net classes, on all or some layers. It names the rules it can't use; KiCad's DRC still checks those on the routed board.

`import` writes a new board and leaves the input alone. `--ground NET` also pours that net over what is left free on every copper layer, below any zones that are there, so fast signals get ground beneath them. Pads keep the tracks they have; the pour joins those and the vias. Export options:

| Option | Meaning | Default |
|---|---|---|
| `--elec SPEC.json` | currents, switching, noise limits and impedances ([ELECTRICAL.md](ELECTRICAL.md)) | none |
| `--keep pours\|all\|none` | which existing tracks stay | `pours`: only those of nets SwiftRoute won't route |
| `--pitch MM` | grid pitch. Rarely needed: fine pins get their own ways out, and `route` tries other pitches by itself | the one that puts the most pads on the grid |
| `--neck MM` | the narrowest track, for the last bit into a fine pin | the project's minimum track width, or 0.127 |
| `--mask auto\|none` | keep tracks out of openings in the solder mask | `auto`: unless the project ignores solder-mask bridges |
| `--route-planes` | allow tracks on inner layers that are one single pour | off |
| `--plane-only LAYER` | with `--route-planes`: keep this layer whole | |
| `--trust-zones all\|planes` | with `planes`, a pad on an outer pour still gets its own via to an inner plane | `all` |
| `--guard-pours auto\|all\|none` | keep tracks from cutting through poured nets | `auto`: all but ground |
| `--thermal pth\|roomy\|all\|none` | which poured pads keep room for thermal spokes | `pth` |
| `--pour NET`, `--route NET` | treat a net as poured, or route it although it has a zone | |
| `--current NET=AMPS` | widen one net's tracks; `--elec` does this better | |
| `--pair P,N` | a differential pair. `X_P`/`X_N` and `X+`/`X-` are found by themselves | |
| `--match NAME=NET,NET[:TOL_MM]` | match these nets' lengths | |
| `--priority CLASS=N`, `--noisy CLASS`, `--quiet CLASS` | order of routing, and classes to keep apart | |

## Tools

| Tool | What it does | Needs KiCad |
|---|---|---|
| `swiftroute-elec BOARD.wb SPEC.json --routes R.wr [--all] [--json F]` | scores a layout electrically | no |
| `swiftroute-elec ROUTED.kicad_pcb SPEC.json` | the same, from KiCad's own filled zones | yes |
| `tools/judge.py BOARD.kicad_pcb OUT.json` | complete nets, vias, length and DRC by type, on a copy | yes |
| `tools/bench.py` | export, route, import and DRC of several boards | yes |
| `tools/elecbench.py` | routes and scores boards that have a spec | yes |
| `tools/randboard.py KIND SEED DIR` | makes a random `motor`, `sensor` or `power` board with its spec | yes |
| `tools/measure.py OUT.json -- CMD...` | time, cores and memory of any command | no |
| `tools/bridge_test.py [BOARD.kicad_pcb ...]` | checks that every pad's copper is exported where KiCad has it | yes |
| `tools/elec_test.py` | checks the electrical formulas against hand calculations | no |
