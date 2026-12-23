# Installing SwiftRoute

SwiftRoute is plain Rust with no libraries beyond the standard one. It is developed on x86-64 Linux; other systems are untested.

## What you need

| For | Install |
|---|---|
| The router and the desk (`swiftroute`) | Rust with `cargo`, edition 2024 (1.85 or later) |
| Boards from other programs, as Specctra DSN | nothing more |
| Going to and from KiCad (`bridge/kicad_bridge.py`) | KiCad with its Python module, `pcbnew`, and `kicad-cli` |
| Electrical scores (`tools/elec.py`) | Python 3 and NumPy |
| SPICE estimates (`spice-eval`), optional | `ngspice` |

Developed with KiCad 10.0.9, Rust 1.100 and Python 3.14. Other versions are untested.

## Build

```bash
git clone <this repository> swiftroute && cd swiftroute
cargo build --release                              # about 4 seconds
export PATH="$PWD/target/release:$PATH"
```

Check it:

```bash
swiftroute route examples/tiny.wb --out /tmp/tiny        # "done: every net routed", exit status 0
python3 -c "import pcbnew; print(pcbnew.Version())"   # KiCad's module is found
python3 tools/elec_test.py                         # "all checks passed"
```

If the second line fails, run the bridge with the Python that comes with KiCad ([TROUBLESHOOTING.md](TROUBLESHOOTING.md)).

## Tests

```bash
cargo test                                         # the checker against its specification, and the program on a small board
```

## For Claude Code

```bash
ln -s "$PWD/skill" ~/.claude/skills/swiftroute
```

`/swiftroute` then teaches the agent the whole loop.
