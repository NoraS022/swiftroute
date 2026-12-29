# Changes

## 0.4.0, not released

- Works from any folder: `bin/swiftroute`, `bin/swiftroute-kicad` and `bin/swiftroute-elec` find the project, KiCad and its Python by themselves. `KICAD_PYTHON`, `KICAD_CLI` and `SWIFTROUTE_BIN` override them.
- The folder is a Claude Code plugin. The skill is shorter, and the manual is in the program: `swiftroute docs`.
- `swiftroute --version`.
- Files are headed `swiftroute-...`. Older ones, headed `wend-...`, still work.
- Fixed: `ask.md` told agents to run `wend resume`, which no longer exists.
- Differential pairs run side by side with even lengths; faster on large boards, with less memory.
- A net whose pads lie on separate boards in one file (a split keyboard) is now routed on each of them, instead of on one. No time goes into the links that can't exist: 181 s became 16 s on such a keyboard.
- `docs/AGENTS.md` is now `docs/DESK.md`.
