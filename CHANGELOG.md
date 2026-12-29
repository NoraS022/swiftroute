# Changes

## 0.4.0, not released

- Works from any folder: `bin/swiftroute`, `bin/swiftroute-kicad` and `bin/swiftroute-elec` find the project, KiCad and its Python by themselves. `KICAD_PYTHON`, `KICAD_CLI` and `SWIFTROUTE_BIN` override them.
- The folder is a Claude Code plugin. The skill is shorter, and the manual is in the program: `swiftroute docs`.
- `swiftroute --version`.
- Files are headed `swiftroute-...`. Older ones, headed `wend-...`, still work.
- Fixed: `ask.md` told agents to run `wend resume`, which no longer exists.
- Differential pairs run side by side with even lengths; faster on large boards, with less memory.
- A net whose pads lie on separate boards in one file (a split keyboard) is now routed on each of them, instead of on one. No time goes into the links that can't exist: 181 s became 16 s on such a keyboard.
- A net that can't get through at its class's width, as between the switches of a keyboard, gets the board's minimum track width, on a finer grid if it takes one. The report names such nets. Nets with a current in the electrical spec and differential pairs keep their width.
- From KiCad, the board's edge and slots are drawn at a fixed 0.05 mm step. On a coarse grid they came out up to 0.1 mm too thick, which closed narrow gaps.
- From KiCad, tracks can start at the pads of a small net tie, whose pads touch.
- `docs/AGENTS.md` is now `docs/DESK.md`.
