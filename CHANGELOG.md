# Changes

## 0.4.0, not released

- Works from any folder: `bin/swiftroute`, `bin/swiftroute-kicad` and `bin/swiftroute-elec` find the project, KiCad and its Python by themselves. `KICAD_PYTHON`, `KICAD_CLI` and `SWIFTROUTE_BIN` override them.
- The folder is a Claude Code plugin. The skill is shorter, and the manual is in the program: `swiftroute docs`.
- `swiftroute --version`.
- Impedance: `"ohms"` in the electrical spec sets a net's or a pair's width on each layer, and `swiftroute ohms` works widths out by itself.
- The license's limits for a large company are 50 people and 10,000,000 USD a year; they were 20 and 2,000,000.
- Files are headed `swiftroute-...`. Older ones, headed `wend-...`, still work.
- Fixed: `ask.md` told agents to run `wend resume`, which no longer exists.
- Differential pairs run side by side with even lengths; faster on large boards, with less memory.
- A net whose pads lie on separate boards in one file (a split keyboard) is now routed on each of them, instead of on one. No time goes into the links that can't exist: 181 s became 16 s on such a keyboard.
- A net that can't get through at its class's width, as between the switches of a keyboard, gets the board's minimum track width, on a finer grid if it takes one. The report names such nets. Nets with a current in the electrical spec and differential pairs keep their width.
- From KiCad, the board's edge and slots are drawn at a fixed 0.05 mm step. On a coarse grid they came out up to 0.1 mm too thick, which closed narrow gaps.
- From KiCad, tracks can start at the pads of a small net tie, whose pads touch.
- `route --time S` stops after about S seconds with the best result so far. Without it a run that was stopped before its first pass ended left nothing.
- `route --pitch MM` works for `.wb` files too, and an unknown option of `route` is an error. Both were ignored without a word.
- Large boards: a pad that can't be reached is recognised at once instead of by searching the whole board, and cleaning up after negotiation no longer takes many times longer on nets of hundreds of pads. The first round on a 414-net board went from 43 to 25 s, the clean-up from 38 to 1.5 s.
- Boards with a grid above 6 million cells start on a coarser one. In 10 minutes A64-OLinuXino (6 layers, 414 nets) went from 106 connections open to 18.
- From KiCad: custom rules for the distance between holes are obeyed, and tracks stay off openings in the solder mask that have no copper, as at some test points.
- `docs/AGENTS.md` is now `docs/DESK.md`.
