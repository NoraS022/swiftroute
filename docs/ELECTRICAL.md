# Electrical routing

A board can have every net joined, few vias and no DRC errors, and still not work: a 5 A rail in a 0.2 mm track, or a sense line beside a switch node. This is how SwiftRoute is told what the circuit needs, how the result is measured, and what the router does about it.

## The spec: `BOARD.elec.json`

```json
{ "ground": "GND", "heat_k": 10, "via_k": 10,
  "nets": {
    "\\+3V3": {"current": {"avg": 0.35, "max": 0.7, "from": ["L2.2"], "to": {"U1.1": 1, "U9.3": 1.5}, "drop_mv": 33}},
    "SW_A":   {"switch": {"dv": 50, "tr": 25e-9, "di": 25, "at": ["Q1.1", "Q2.5"]}},
    "I_A":    {"z": 100, "c": 1e-9, "noise_mv": 3},
    "GHA":    {"nh": 25},
    "SPI_.*": {"z": 50, "c": 1e-11, "noise_mv": 400, "fast": true, "bare_mm": 15},
    "RF_OUT": {"ohms": 50} },
  "pairs": [{"nets": ["USB_DP", "USB_DM"], "ohms": 90, "gap_mm": 0.15, "mismatch_mm": 3.8, "area_mm2": 20}] }
```

- A key is a net's exact name, or a regular expression for whole names. Later entries add to earlier ones.
- It is the electrical part of the extra file. [EXTRA.md](EXTRA.md) says where to find each figure, and lists the keys for boards from DSN. `null` and lines that start with `//` are allowed.
- Without `to`, all other pads share the current equally.
- `current`: `avg` is the rms current (heat), `max` the peak (drop), in amperes. `from` lists the source pads, `to` the load pads with their shares.
- `switch`: a net that makes noise. `dv` volts and `di` amperes change in `tr` seconds. `at` lists the pads of the loop that carries the fast current, when the net is a pour.
- `noise_mv`: what a net stands, with its impedance `z` in ohms and capacitance `c` in farads. `nh`: the inductance it stands.
- `fast`: needs ground beside it. `bare_mm` is how far it may run without.
- `ohms`: the impedance the track shall have, or for an entry of `pairs` the pair's differential impedance at `gap_mm`. SwiftRoute works out the width per layer.

`examples/bldc/bldc.elec.json` is a real motor controller, and `examples/agentbud/` a small wearable computer, with a page on where each figure comes from. The currents of their rails and their noise limits are estimates, not measurements.

## Measuring: `swiftroute-elec ROUTED.kicad_pcb SPEC.json`

Or, without KiCad, `swiftroute-elec BOARD.wb SPEC.json --routes ROUTES.wr`. That one draws the ground pours itself, approximately. Copper that was on the board before routing counts too; until 2026-12-23 it was left out here, and nets that relied on it were called open.

| Figure | Method |
|---|---|
| Drop, loss | Kirchhoff's equations over the net's tracks, vias and pads; over a 0.2 mm grid of its copper if it is poured. Copper 1.72e-8 Ωm, layer thickness from the stackup, 20 µm via plating |
| Heat | IPC-2221, I = k ΔT^0.44 A^0.725 with k = 0.048 outside and 0.024 inside, on each piece of track at its own current. Pieces under 1 mm count by their length. A via barrel counts as an inner conductor |
| Noise | Coupling 1 / (1 + (D/H)²), as mutual capacitance into the net's impedance and mutual inductance times dI/dt, filtered by the net's capacitance. The sources add up as the root of their squares |
| H | Height over the nearest ground copper above and below; over a hole in the ground, the distance to its edge counts too |
| Inductance | The track's own over ground, plus 5.08 h (ln(4h/d) + 1) per via (h and d in inches) |
| Bare | Length with no ground on the next layer up or down within 0.5 mm |
| Impedance | Length that is more than 10% off, or has no plane beside it, outside the net's pads. From the track's width, the poured copper beside it and the distance to its partner at each point. Limit: 2 mm, or a tenth of the net if that is more |

A net that isn't joined fails all its checks. `stress` is the geometric mean of value over limit.

`tools/elec_test.py` compares each formula with a hand calculation. Against other sources: IPC-2221's inner constant reproduces a published example (5 A, 10 K, 390 square mils); the via formula reproduces a published test case; the BLDC phase path comes to 0.174 mΩ, where the project's own solver gives 0.155.

**What it is not.** These are estimates for comparing layouts, not a field solver's or a thermal camera's figures. IPC-2221 ignores planes and overstates the heat of tracks near them. The coupling formula is an upper bound. The impedance is a field solution (next section), but of an ideal cross-section. Noise is the spike at a switching edge: an ADC that samples between edges doesn't see it, a comparator does. The drop in the ground return, resonance and radiation are not modelled.

## Impedance: `swiftroute ohms`

```
$ swiftroute ohms board.wb 50 90/0.15 0.2@F.Cu
50 F.Cu 0.360 mm                 # 50 ohm needs this width; a line for each layer
90/0.15 F.Cu 0.260 mm            # a 90 ohm pair with 0.15 mm between its tracks
0.2@F.Cu 66.1 ohm                # what a width gives; 0.2/0.15@F.Cu for a pair
```

**Method.** A track's impedance is 1 / (c √(C C₀)): C is its capacitance per length, and C₀ the same with air for all insulation. Both come from the electric field in the board's cross-section, solved on a grid that is fine at the copper's edges. So one method covers outer and inner layers, uneven stacks, thick copper, solder mask, ground poured beside the track, and pairs, where closed formulas need a case for each. The nearest *plane* above and below counts, not merely the next layer. A pair is solved with its tracks at opposite voltage.

**How good it is.** Within 1% of the exact solution for a track between two planes (Cohn), of Hammerstad and Jensen's formula for one over a plane, and of the field solutions in the tests of KiCadRoutingTools, with mask, thick copper and pairs. `cargo test ohms -- --nocapture` lists them all.

**What it leaves out:** the slanted sides that etching gives a track, the weave of the glass, losses, and permittivity changing with frequency. Vias and pads have no width to choose. Your stack-up's figures are a few percent uncertain as well, so for a controlled-impedance order let the board house confirm the widths.

## What the router does

`swiftroute-kicad export --elec SPEC.json`, or for a DSN file `swiftroute import --extra SPEC.json`, turns the spec into instructions per net (FORMATS.md):

- **Width.** The width each layer needs for the heat (at 60% of the limit) and the drop. Tracks start as wide as the net's smallest pad allows, up to 0.8 mm. After routing, `widen` grows them step by step into free room, up to 5 mm.
- **Price by resistance.** For such a net, a cell where fixed copper leaves less than the wanted width costs more in proportion, and thin inner copper costs more. A cheap way is then a way of low resistance.
- **Room.** Other nets pay to run where such a net wants to grow.
- **Parallel vias** beside those of nets whose current needs them.
- **Noise.** Loud and sensitive nets each spread a field over their surroundings, and each pays for the other's. The field of a long straight track is the coupling formula above. Pads, pours and switching loops have fields too. Loud copper doesn't grow towards sensitive copper.
- **Impedance.** Each net with `ohms` gets its width per layer and keeps it: it isn't widened. Pairs run side by side at a gap of whole grid cells, and the width makes up for the gap. Layers without a plane beside them cost three times as much.
- **Return path.** Layers with no ground beside them cost 2 to 3 times as much for fast, loud or sensitive nets.
- **Short nets first.** Gate, bootstrap, crystal and sensitive nets give way less, so others detour around them.

The checker judges the final copper, widened tracks included. If it refused them, the widening would be undone, never a net.

## Test boards: `tools/randboard.py KIND SEED DIR`

Random boards of three kinds (motor, sensor, power) from circuit blocks, with random currents, speeds, sensitivities, part sizes and placement, and the spec to match. `tools/elecbench.py` routes and scores a set of them.

## Sources

- [IPC-2221 and nearby planes](https://resources.altium.com/p/ipc-2221-vs-2152-truth-about-pcb-trace-current-ratings), [Altium's notes on the formula](https://resources.altium.com/p/ipc-2221-calculator-pcb-trace-current-and-heating)
- [TI SLVA959B, Best Practices for Board Layout of Motor Drivers](https://www.ti.com/document-viewer/lit/html/SLVA959B/GUID-99F1F12E-1ABB-4641-85C6-3D0E395E6E91): short, wide gate traces, few vias in them
- [Crosstalk estimate after H. Johnson](https://www.freelists.org/post/si-list/Estimating-Crosstalk,14), and its limits
- [Via formulas and test case](https://docs.rs/pcb-toolkit/0.1.5/src/pcb_toolkit/via.rs.html)
- [Return path discontinuities](https://resources.pcb.cadence.com/blog/how-do-return-path-discontinuities-create-emi-in-high-speed-pcbs)
