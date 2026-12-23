# Agent Bud Rev 0.2: electrical spec (draft)

`agentbud.elec.json` tells SwiftRoute what each net of the board carries and tolerates. **Every current, edge speed and noise limit in it is an estimate.** Nothing was measured, and no datasheet was read for it. It was written from the project's schematic scripts, `docs/DESIGN.md` and `docs/RESEARCH.md`.

## Correct these first

| Net | Average / peak | Allowed drop | Where it comes from |
|---|---|---|---|
| `VBAT`, `VSYS` | 0.45 / 1.0 A | 37 mV (1%) | The project's own estimate of 0.8 to 1.3 W while working, at 3.4 V and with converter losses. The peak is a guess |
| `VDD_0V9` | 0.4 / 0.9 A | 27 mV (3%) | Guess for the RV1106G3's logic. The design allows 0.81 to 0.95 V |
| `VDD_CPU` | 0.35 / 0.8 A | 28 mV (3%) | Guess for one Cortex-A7 at 1.2 GHz, under the regulator's 1 A. The design allows 0.85 to 1.05 V |
| `VCC_DDR` | 0.15 / 0.4 A | 15 mV | Guess. The limit is tight because the rail is set to 1.32 V and must stay above 1.283 V |
| `VCC_3V3` | 0.25 / 0.6 A | 66 mV (2%) | Guess, mostly the Wi-Fi chip while sending |
| `3V3_AON` | 0.3 / 0.8 A | 33 mV (1%) | `VCC_3V3` through the load switch, the supervisor, and the motor |
| `VBUS` | 0.3 / 0.5 A | 50 mV (1%) | A 500 mA USB port |
| `MOTOR_N` | 0.08 / 0.12 A | 50 mV | 80 mA from the schematic's note; the start-up peak is a guess |
| Other rails | | | Small guesses |

## The rest

- **Switch nodes:** 4.2 V (a full cell) or 3.3 V, in 5 ns. The 5 ns is a typical figure for small regulators, not from their datasheets.
- **Feedback nets:** the impedance is worked out from the divider resistors in the schematic. The limit is 2% of a 0.6 V reference, 12 mV. Each regulator's own switch node is left out.
- **Microphones:** 1 mV, a guess at what stays inaudible.
- **Camera pairs:** matched to 0.1 mm, the figure in the project's layout notes.
- **Not covered:** the 50 Ω antenna line and the 90 and 100 Ω pairs. SwiftRoute doesn't check impedance.

## What it says about the finished layout

`out/agentbud-579` (131 of 131 nets, routed before this spec existed), scored with `tools/elec.py`: **50 of 155 checks are over their limit.**

| Net | Drop at peak | Heating | Consequence, if the currents are right |
|---|---|---|---|
| `VDD_CPU` | 119 mV (28 allowed) | 102 K | 0.82 V at the chip, below its 0.85 V minimum |
| `VDD_0V9` | 170 mV (27) | 105 K | 0.73 V, below its 0.81 V minimum |
| `VCC_DDR` | 63 mV (15) | 6 K | 1.26 V, below its 1.283 V minimum |
| `VBAT` | 362 mV (37) | 77 K | the cell looks empty early |
| `VCC_3V3` | 164 mV (66) | 20 K | |
| `VBUS` | 115 mV (50) | 31 K | |

The voltages at the chip assume the regulator holds its set voltage at the inductor. Also over their limits: all three camera pairs in length (`CSI_D1` by 47 mm), microphone 1 in noise, and several fast nets that run without ground beside them.

**Part of the heating came from the clean-up.** `tidy` removed copper that wasn't needed to join the nets. It spares nets that a spec gives a current, but there was no spec then. That took `VDD_0V9` from 59 to 105 K and `VDD_CPU` from 44 to 102 K. Both were far over the limit of 10 K before it, too.

So this layout is fully connected but not ready to make. Correct the currents above, then route again with the spec.

```bash
python3 tools/elec.py BOARD.wb examples/agentbud/agentbud.elec.json --routes ROUTES.wr --all
```
