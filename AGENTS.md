# For agents working on this code

To *use* SwiftRoute, read [skills/swiftroute/SKILL.md](skills/swiftroute/SKILL.md) instead.

```bash
cargo build --release && cargo test --release      # the router, and the checker against its specification
python3 tools/elec_test.py                         # the electrical formulas; needs NumPy
python3 tools/bridge_test.py                       # the bridge; needs KiCad's Python module
```

| Folder | What it is |
|---|---|
| `check/` | the checker. **Don't change it with other work**: its code was formally proved, and any change voids that. Say so first |
| `router/` | the router, the DSN reader and the desk. Safe Rust, no dependencies, no `unsafe` |
| `bridge/`, `tools/` | Python for KiCad, electrical scores and benchmarks |
| `bin/` | launchers. They find the project from their own place |
| `skills/`, `.claude-plugin/` | the skill, and what makes this folder a Claude Code plugin |

- **No fixed paths.** Nothing may name a home folder or assume where the project is. Find things from the file's own place, the `PATH` or a documented variable.
- **The same input gives the same routes**, byte for byte. If routes change, say so and measure ([docs/BENCHMARK.md](docs/BENCHMARK.md)).
- **A new command or option** goes in `HELP` (`router/src/main.rs`) and `docs/COMMANDS.md`, and in the skill only if the main loop changes. `swiftroute docs` prints the files in `docs/`, so a new page also goes in `DOCS`.
- **Files say `swiftroute-board 1`** and so on. Readers also take `wend-`, the first name, and the bridge still writes it for older programs.
- **Two licenses.** What imports `pcbnew` is GPL-3.0-or-later, and the rest is under `LICENSE`. Don't move code from the first to the second.
