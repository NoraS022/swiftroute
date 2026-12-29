# The extra file: what a DSN file can't say

A Specctra file carries pads, nets, widths and clearances. It doesn't say how large the pads' holes are, how thick the copper is, that a net carries 5 A, or that another one can't stand noise. SwiftRoute uses all of that if you write it in one JSON file next to the board.

```
swiftroute extra board.dsn                                        # 1. writes board.extra.json, a form for this board
$EDITOR board.extra.json                                          # 2. fill in what you know
swiftroute import board.dsn --extra board.extra.json              # 3. read back what it understood
swiftroute route board.dsn --extra board.extra.json --out r --pause never
swiftroute-elec r/board.wb board.extra.json --routes r/routes.wr      # 4. score the result (needs numpy)
```

- **`null` means "not known yet"** and changes nothing. A half-filled form is fine, and step 3 counts what is still null.
- **Lines that start with `//` are comments.** Write `"about": "..."` in any `{...}` to say where a figure comes from.
- **Mistakes are named.** A wrong key or a figure out of range stops with an error. A net or pin that the board doesn't have gives a note. Read the notes: a net with a misspelled name gets nothing.
- The form is never written over.

A filled-in example is [`examples/tiny.extra.json`](../examples/tiny.extra.json), for `examples/tiny.dsn`.

## Filling it in, most useful first

A wrong figure gives a confident wrong layout. Leave out what you can't find, and mark a guess as one in `about`.

### 1. The board (five minutes, helps every net)

| Key | Where to find it | If you leave it out |
|---|---|---|
| `edge_mm` | your board house's rules, "copper to board edge" | 0.3, or the clearance if larger |
| `hole_clearance_mm` | the same page, "hole to hole" | 0.25 |
| `copper_mm` | your order: 1 oz is 0.035, half an ounce 0.0175. One figure per layer, from the top down | 0.035 outside, 0.0175 inside |
| `gaps_mm` | the stack-up drawing: insulation between each two layers, from the top down | with 4 layers 0.2104, 1.065, 0.2104; else 1.5 mm split evenly |
| `pad_holes_mm` | the part's drawing or your footprint: the drill | each hole counts as wide as its pad: safe, but vias keep further away than they need to |
| `er` | the stack-up table: permittivity of each insulation, from the top down. Only for impedances | 4.4 |
| `mask_mm`, `mask_er` | the solder mask's thickness and permittivity. Only for impedances | 0.01 and 3.3 |
| `via_holes_mm` | your via settings | read from the via's name if it says, else half the via |
| `ground` | the net whose plane returns the current | `GND` |

A key in the two hole tables is a padstack (the form lists them), a pin such as `"J1.2"`, or a pattern. The last one that fits counts.

### 2. Currents (worth more than any router setting)

For every net above about 0.3 A:

```
"VCC": {"current": {"avg": 1.2, "max": 2.0, "from": ["J1.3"], "to": {"U1.4": 3, "U2.4": 1}, "drop_mv": 50}}
```

| Key | Meaning | Where to find it |
|---|---|---|
| `avg` | rms amperes: sets the heating | the sum of the loads' typical supply currents, from their datasheets |
| `max` | peak amperes: sets the voltage drop. `avg` if left out | the loads' maximum currents, or the regulator's limit |
| `from` | the pins the current comes from | the regulator's output, or the inductor after it; a connector; a transistor. **Not** a capacitor |
| `to` | the pins it goes to, with their shares | the chips that use it. `{"U1.4": 3, "U2.4": 1}` gives U1 three quarters. Left out: every other pin alike, capacitors too, which is only a rough guess |
| `drop_mv` | volts lost from source to load at `max`, in mV | 1% of the rail is a fair start: 33 for 3.3 V |

Both `avg` and `from` are needed. The form lists each net's pins above it, chips and connectors first.

### 3. What makes noise, and what minds it

They work together: without both, the router has nothing to keep apart.

```
"SW":  {"switch": {"dv": 24, "di": 3, "tr": 10e-9}},
"FB":  {"noise_mv": 10, "z": 10000, "c": 1e-11}
```

| Key | Meaning | Where to find it |
|---|---|---|
| `switch.dv`, `switch.di` | volts and amperes that change at each edge | switch node: the input voltage and the inductor's current. Gate: the gate voltage and the driver's peak current. Logic: its supply and about 0.02 A |
| `switch.tr` | seconds the edge takes (10 ns is `10e-9`) | the "rise time" of the transistor, driver or converter |
| `switch.at` | only for a poured switch node: the pins of the loop that carries the fast current | the transistors' pins, and the input capacitor's |
| `noise_mv` | the noise the net stands, in mV | feedback: 1% of its reference. ADC input: a few steps of the converter (3.3 V in 12 bits is 0.8 mV a step). Logic: about 400 for 3.3 V |
| `z` | ohms of what drives it. 50 if left out | a divider: its two resistors in parallel. An amplifier's or chip's output: 20 to 100 |
| `c` | farads on the net at the receiver. 10 pF if left out | the filter capacitor, else the input's 5 to 10 pF |
| `ignore` | nets whose noise doesn't matter here | a converter's feedback and its own switch node, if it samples between edges |
| `nh` | nanohenries the net stands | gate and bootstrap nets: 15 to 25. Crystal: 10 |

### 4. Fast nets, pairs and equal lengths

| Key | Meaning |
|---|---|
| `"fast": true` | keep ground beside it: clocks, USB, SPI, CAN. `bare_mm` is how far it may run without (5 for USB, 15 for slow buses) |
| `"ohms": 50` | the track's impedance: SwiftRoute works out the width on each layer ([below](#impedance)) |
| `pairs`: `nets`, `gap_mm`, `ohms`, `mismatch_mm`, `area_mm2` | with `gap_mm` or `ohms` the two are routed side by side; `ohms` is the pair's differential impedance. The others are limits for the score. Pairs named `X_P`/`X_N`, `X_DP`/`X_DN`, `X_DP`/`X_DM` or `X+`/`X-` are found without an entry |
| `match`: `name`, `nets`, `tolerance_mm`, `length_mm` | nets of equal length: the shorter ones get bends where there is room, until they are within `tolerance_mm` (0.5) of the longest, or of `length_mm`. `report.txt` says if it worked |

#### Impedance

```
"nets":  {"RF_OUT": {"ohms": 50}},
"pairs": [{"nets": ["USB_DP", "USB_DM"], "ohms": 90, "gap_mm": 0.15}]
```

- **What to ask for** is in the standard or the chip's datasheet: 50 for radio, 90 for USB, 100 for Ethernet, HDMI and LVDS. A short slow track needs none. `ohms` is what the track shall be; `z` in section 3 is what drives it.
- **It needs a plane.** The width follows from the distance to the planes above and below, so a layer without one gets no width and costs three times as much. A board without planes gets a note, and nothing changes.
- **Fill in `gaps_mm`, `copper_mm` and `er`** from the board house's stack-up. A wrong gap gives a wrong width. The import prints each width it chose.
- **On two layers** 50 ohm takes about 2.9 mm on a 1.6 mm board: too wide for most parts. That is physics, so take four layers.
- **Pairs like a fine grid.** Their tracks lie whole cells apart, and slanted parts come out further apart than straight ones. `--pitch 0.05` or `0.1` keeps them closer.
- `width_mm` wins over `ohms`, and `ohms` over the width for a `current`.

### 5. Rules for single nets

| Key | Meaning |
|---|---|
| `width_mm` | this width instead of the DSN's; `current` then doesn't choose the starting width |
| `clearance_mm` | more clearance than the DSN's, for instance for high voltage. Never less |
| `priority` | higher is routed first and keeps its place; 0 is normal |
| `layers` | price of a layer in percent, 100 or more: `{"In2.Cu": 300}` keeps a net off In2 unless it must |
| `pours` | layers on which you will pour this net over the whole board *after* routing: `["B.Cu"]`. Its pads there count as joined, so do pour it |

A net can hold keys from several of these groups. A net's name can also be a pattern for whole names: `"SW_[ABC]"`, `"SPI_.*"`, `"D\\d+"` (a backslash is written twice). A key that is exactly a net's name means only that net, so `"+3V3"` needs nothing special. Entries for the same net add up, and the later one wins. Blanks in names are written `_`.

## Reading back what it understood

```
$ swiftroute import examples/tiny.dsn work/tiny.wb --extra examples/tiny.extra.json
...
examples/tiny.extra.json: 1 nets with a current, 1 noisy, 1 sensitive; 0 pairs, 1 groups of equal length
  VCC: wants 0.664 mm on Top Layer, 2.740 mm on Ground, 2 vias side by side
```

**Check each width against your own feeling.** 5.000 mm is the most it asks for, so a signal that wants 5 mm has a wrong current or a `drop_mv` that is far too small. A net that wants more than its parts have room for belongs in a pour. The router starts such tracks as wide as the smallest pad allows and widens them afterwards where there is room.

After routing, `swiftroute-elec` lists what is over its limit, worst first. [GUIDE.md](GUIDE.md#5-judge-it-electrically) says what helps with each, and [ELECTRICAL.md](ELECTRICAL.md) how the figures are worked out and what they are not.

## For an agent filling it in

1. Run `swiftroute extra`. Its sorting is a guess **from the names alone**.
2. Fill in from the schematic, the bill of materials and the datasheets. Put the source of each figure in `about`: `"U3 datasheet, table 6.5"`, or `"guess: typical for an STM32G4"`.
3. Ask the designer what files can't tell, in one go: the largest load current of each supply, the input voltage range, the board house and stack-up, which measurements matter most, and what will be poured afterwards.
4. Leave the rest `null`, run `import` and read the notes. Tell the designer which figures are guesses before anyone orders the board.

## With KiCad

`swiftroute-kicad export --elec` and `swiftroute-elec` read the same file. From KiCad's own board the bridge already knows the holes, the rules, the layer stack and the pours, so it uses only `ground`, `heat_k`, the electrical keys in `nets`, and the `pairs` that have `ohms`. It ignores `board`, other `pairs`, `match` and the keys of section 5; it has options for those ([COMMANDS.md](COMMANDS.md#the-bridge-bridgekicad_bridgepy)).
