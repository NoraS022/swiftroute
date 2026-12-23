# Installing wend

wend runs on x86-64 Linux. There are two builds of the same source:

| | Test build | Verified build |
|---|---|---|
| Command | `python3 tools/smoke.py DIR` | `bazel build //check:wend_check //wend:wend` |
| Needs | Rust (`cargo`) and Python 3 | the Rattle toolchain, built from source |
| First-time setup | seconds | hours |
| Proofs checked | **no** | yes |
| Use it for | trying wend, everyday routing, changing the router | signing off a board that matters |

Start with the test build. KiCad's own DRC checks the finished board whichever you use.

## What you need

| For | Install |
|---|---|
| The router and the desk (`wend`) | Rust with `cargo`, edition 2024 (1.85 or later) |
| Going to and from KiCad (`bridge/kicad_bridge.py`) | KiCad with its Python module, `pcbnew`, and `kicad-cli` |
| Electrical scores (`tools/elec.py`) | Python 3 and NumPy |
| SPICE estimates (`spice-eval`), optional | `ngspice` |

Developed with KiCad 10.0.9, Rust 1.100 and Python 3.14. Other versions are untested.

## Test build

```bash
git clone <this repository> wend && cd wend
python3 tools/smoke.py build                       # prints the path of the program it built
export PATH="$PWD/build/target/release:$PATH"
```

Check it:

```bash
wend route examples/tiny.wb --out /tmp/tiny        # "done: every net routed", exit status 0
python3 -c "import pcbnew; print(pcbnew.Version())"   # KiCad's module is found
python3 tools/elec_test.py                         # "all checks passed"
```

If the second line fails, run the bridge with the Python that comes with KiCad ([TROUBLESHOOTING.md](TROUBLESHOOTING.md)).

## Verified build

This needs a built Rattle checkout at `../rattle/rattle`, seen from this folder. The path is in `MODULE.bazel`. Rattle's README asks for x86-64 Linux with AVX2, `gcc`, `rustup` and Bazelisk installed as `bazel`; building its compiler takes four to six hours on 12 cores and 32 GiB of memory.

```bash
cd ../rattle/antt && rustup target add x86_64-unknown-linux-musl
cd ../rattle && ./bootstrap.sh                     # hours; may be silent for one of them
cd ../../wend
bazel build //check:wend_check //wend:wend         # every proof must check, or this fails
bazel-bin/wend/wend help
```

`//wend:wend_fast` is the same program without proofs. What the proofs cover, and what they don't, is in [DESIGN.md](DESIGN.md).

> The verified build last passed for v0.2.0. The electrical routing, the group moves and the agent's desk came later and have only been through the test build.

## For Claude Code

```bash
ln -s "$PWD/skill" ~/.claude/skills/wend
```

`/wend` then teaches the agent the whole loop.
