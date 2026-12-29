# Installing SwiftRoute

SwiftRoute is plain Rust with no libraries beyond the standard one. It is developed on x86-64 Linux; other systems are untested.

## What you need

| For | Install |
|---|---|
| The router and the desk (`swiftroute`) | Rust with `cargo`, edition 2024 (1.85 or later) |
| Boards from other programs, as Specctra DSN | nothing more |
| Going to and from KiCad (`swiftroute-kicad`) | KiCad with its Python module, `pcbnew`, and `kicad-cli` |
| Electrical scores (`swiftroute-elec`) | Python 3 and NumPy |
| SPICE estimates (`spice-eval`), optional | `ngspice` |

Developed with KiCad 10.0.9, Rust 1.100 and Python 3.14. Other versions are untested.

## Build

```bash
git clone https://github.com/NoraS022/swiftroute.git && cd swiftroute
export PATH="$PWD/bin:$PATH"                         # put this in your shell's profile to keep it
swiftroute --version                               # the first run builds it, in under a minute
```

Check it:

```bash
swiftroute route examples/tiny.wb --out work/tiny        # "done: every net routed", exit status 0
swiftroute-kicad --help                               # KiCad's module is found
python3 tools/elec_test.py                         # "all checks passed"
```

The folder can be anywhere, and moved later. If the second line fails, set `KICAD_PYTHON` to the Python that comes with KiCad ([TROUBLESHOOTING.md](TROUBLESHOOTING.md)). Links to the files in `bin/` work too, for instance from `~/.local/bin`.

## Tests

```bash
cargo test                                         # the checker against its specification, and the program on a small board
```

## For Claude Code

The folder is a plugin, and its own marketplace. In Claude Code:

```
/plugin marketplace add NoraS022/swiftroute        # or the path to your own copy
/plugin install swiftroute@swiftroute
```

That brings the skill and the commands. To try it for one session: `claude --plugin-dir /path/to/swiftroute`.

## For other agents

Most read skills from a folder of their own: link or copy `skills/swiftroute` there, and put `bin/` on the `PATH`. An agent with only the program can read `swiftroute docs guide`.
