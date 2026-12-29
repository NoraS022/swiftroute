---
name: swiftroute
description: Route a PCB with SwiftRoute, a small command-line router with a separate checker, from KiCad or any program that writes Specctra DSN, then finish and check it. Use when the user wants a board routed, partly routed, or a routed board improved (open nets, vias, noise, voltage drop), wants routing candidates compared, or mentions SwiftRoute.
allowed-tools: Bash(swiftroute:*) Bash(swiftroute-kicad:*) Bash(swiftroute-elec:*)
---

# Routing with SwiftRoute

Three commands: `swiftroute` routes, shows and edits; `swiftroute-kicad` goes to KiCad and back; `swiftroute-elec` scores a layout electrically. If they aren't found, they are in `bin/` of the SwiftRoute folder, two levels above this file.

**The manual is in the program.** `swiftroute docs` lists the pages. Read `swiftroute docs guide` before your first board and `swiftroute docs desk` before your first edit.

## Rules

- **Never write to the user's board.** Work on a copy, import into a new file, say where it is, and let them decide.
- **Copy the `.kicad_pro` too, and `.kicad_dru` if there is one**, under the same name as the board. The rules are in them.
- **Only the checker's verdict counts as clean**, and KiCad's DRC has the last word. Never call a board done while nets are open.
- **Ask what the board carries.** Above about half an ampere, or with analog inputs, write an electrical spec from the schematic and datasheets, and say which figures are guesses (`swiftroute docs electrical`).

## The loop

```bash
mkdir -p work && cp BOARD.kicad_pcb work/board.kicad_pcb && cp BOARD.kicad_pro work/board.kicad_pro && cd work
swiftroute-kicad export board.kicad_pcb board.wb                         # --elec board.elec.json if you have a spec
swiftroute route board.wb --out r --pause never                          # seconds to minutes: run it in the background
swiftroute look board.wb r/routes.wr                                     # what is still open, and what boxes it in
swiftroute edit board.wb r/routes.wr edits.txt                           # close it: `auto * push=5`, then groups of edits
swiftroute-kicad import board.kicad_pcb r/routes.wr routed.kicad_pcb --map board.wb.json
cp board.kicad_pro routed.kicad_pro && swiftroute-kicad drc routed.kicad_pcb
```

Not KiCad: `swiftroute route board.dsn --out r --pause never`, and the user imports `r/routes.ses` (`swiftroute docs dsn`).

| Exit status of `route` | Meaning | Next |
|---|---|---|
| 0 | every net routed, and the checker accepts it | import |
| 4 | some nets open, the rest clean | the desk: `look`, `edit` |
| 3 | paused, only without `--pause never` | `swiftroute docs pause` |
| 2 | the checker refused it: a bug | keep the files and tell the user |
| 1 | bad file or option | read the message |

## Choices before you export

| The board | Option |
|---|---|
| Two ground planes and too little room | `--route-planes --plane-only In1.Cu`: tracks may use the other plane |
| No ground plane | nothing now; `import --ground GND` pours ground afterwards |
| Ground poured on outer layers | pour *before* export, and `--trust-zones planes` |
| Tracks to keep | `--keep all` |
| Dense, and memory to spare | `route --tries 4`: four seeds on four threads |

## Finishing

Write many edits at once: ten rival plans in one file with `--rivals` beat ten single edits. `--png` gives a picture to look at, with white where a track may run. If the same few nets fail every time, the placement is the cause: say which part to move.

## Tell the user

How many nets are routed of how many, the checker's verdict, KiCad's DRC summary, the nets left and why, what you drew by hand, and the path of the copy.
