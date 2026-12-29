# driving_cell

```
a --> BUF u1 --> n1 --> ff1/D     a: driven by BUF, loaded by BUF/A alone (2.0 fF)
b --> BUF u2 --> n2 --> ff2/D     b: the same cell, behind 4 fF of wire
c --> INV u3 --> n3 --> ff3/D     c: driven by INV, which inverts
d --> BUF u4 --> n4 --> ff4/D     d: driven by NAND2X, which no instance names
clk --> BUF ckbuf --> clk1 --> ff1..ff4/CK
ff1/Q --> dout
```

Four inputs, each through one cell to a register, and a clock through a
buffer, for `set_driving_cell`. The library beside the netlist holds the
`INV`, `BUF` and `DFF` of `fixtures/chronos_test_stdcells.lib`, whose numbers
are linear in the input transition `s` and the load `c`, and `NAND2X`, whose
two input pins have different arcs to its output, so that the arc a command
names can be read off the port:

| Cell, arc | Delay (ps) | Transition (ps) |
|---|---|---|
| `BUF`, A → Z | `14 + 0.30 s + 0.6 c` | `10 + 0.20 s + 0.5 c` |
| `INV`, A → ZN | rise `20 + 0.40 s + 0.8 c`, fall `15 + 0.30 s + 0.6 c` | `10 + 0.20 s + 0.5 c` |
| `NAND2X`, A → ZN | rise `12 + 0.30 s + 0.6 c`, fall `9 + 0.25 s + 0.5 c` | rise `8 + 0.10 s + 0.3 c`, fall `9 + 0.15 s + 0.35 c` |
| `NAND2X`, B → ZN | rise `18 + 0.35 s + 0.7 c`, fall `16 + 0.30 s + 0.65 c` | rise `11 + 0.20 s + 0.4 c`, fall `13 + 0.25 s + 0.45 c` |

Written for this repository. MIT licensed, like the rest of the repository.

## What the oracle does with a driving cell

Observed on OpenSTA 3.1.0, the `sta` executable of the `openroad/orfs` image
the captures of `../README.md` name, run as an external program on probes of
these cells, before anything was implemented:

* The port pays a delay and takes a transition from the driving cell. The
  transition is the value of the arc's transition table at the load of the
  port's net. The delay is what the load adds to the arc's delay table: its
  value at the load less its value at no load, found by interpolating the
  table, so that the intrinsic delay of the cell stays out of the arrival.
  `BUF` at 2.0 fF gives `0.6 * 2.0 = 1.2` ps, not `14 + 1.2`.
* The load is the net of the port: its pin capacitances, per edge
  (`rise_capacitance` for the rising edge), its `set_load` wire capacitance
  and the capacitance a SPEF file states.
* The transition at the input pin of the cell is `-input_transition_rise` or
  `-input_transition_fall`, zero where neither is stated, chosen by the edge
  of the output: the same edge for a `positive_unate` arc, the other one for
  a `negative_unate` arc and for a `non_unate` arc. An arc that states no
  `timing_sense` takes the sense from the `function` of its pin: `A` keeps the
  edge, `A'`, `(A B)'` and the select of a multiplexer turn it over.
* `-rise` and `-fall` choose the edge of the port, `-min` and `-max` the
  analysis, each of the four combinations apart. Where no driving cell drives
  an edge under an analysis, the port has the transition of
  `set_input_transition` and no delay; where one drives, `set_input_transition`
  gives way, whatever the order of the commands.
* Without `-pin`, the one output pin of the cell drives, and a cell with
  several outputs is an error. Without `-from_pin`, the arc from the first
  input pin of the cell, in the order the library states its pins, that has
  an arc to the output drives.
* An ideal clock takes no notice of the driving cell of its port: its edges
  stay where they are and its transition stays that of `set_clock_transition`.
  A propagated clock pays the delay and takes the transition, and its network
  carries both to the clock pins. The clock timed as data pays the cell in
  either case.
* An input pin named with `-pin`, or a `-from_pin` with no arc to the output,
  leaves the port with no driving cell and no error; an unknown cell or pin
  is an error; an output port is silently ignored. `chronos::sdc` refuses
  each of these at the command, naming the object.

## The ports ([driving_cell.sdc](driving_cell.sdc))

The inputs arrive 20 ps after the clock edge. The loads are 2.0 fF, the
capacitance of the cell behind each port, except `b`, which adds the 4 fF of
its wire load.

| Port | Driving cell | Edge | Load (fF) | Delay (ps) | Transition (ps) | Arrival (ps) |
|---|---|---|---|---|---|---|
| `a` | `BUF`, no input transition | both | 2.0 | `0.6 * 2.0` = 1.2 | `10 + 0.5 * 2.0` = 11.0 | 21.2 |
| `b` | the same `BUF`, `-pin` omitted | both | 6.0 | 3.6 | 13.0 | 23.6 |
| `c` | `INV`, input 10 ps rise, 20 ps fall | rise, from the input fall | 2.0 | `0.8 * 2.0` = 1.6 | `10 + 0.2 * 20 + 1.0` = 15.0 | 21.6 |
| `c` | | fall, from the input rise | 2.0 | `0.6 * 2.0` = 1.2 | `10 + 2.0 + 1.0` = 13.0 | 21.2 |
| `d` | `NAND2X`, no `-from_pin`: the arc from `A` | rise | 2.0 | 1.2 | `8 + 0.3 * 2.0` = 8.6 | 21.2 |
| `d` | | fall | 2.0 | `0.5 * 2.0` = 1.0 | `9 + 0.35 * 2.0` = 9.7 | 21.0 |

The same cell behind two loads gives two transitions, 11.0 ps at `a` and
13.0 ps at `b`. The `set_input_transition` stated on `b` before the driving
cell and on `c` after it gives way to the cell. The clock port switches in
10 ps and the clock, propagated through `ckbuf`, reaches the clock pins at
`14 + 0.30 * 10 + 0.6 * 6.0` = 20.9 ps behind a transition of
`10 + 2.0 + 3.0` = 15.0 ps.

## The other cases

| Case | What changes | At the port |
|---|---|---|
| [from_pin.sdc](from_pin.sdc) | `-from_pin B` on `d` | rise 0.7 * 2.0 = 1.4 ps behind `11 + 0.8` = 11.8 ps, arrival 21.4; fall 0.65 * 2.0 = 1.3 ps behind `13 + 0.9` = 13.9 ps, arrival 21.3 |
| [edges_bounds.sdc](edges_bounds.sdc) | `a`: `-rise`; `b`: `-min` on `BUF`, `-max` on `INV`; `d`: `-rise -min` from `A`, `-fall -max` from `B`; the rest by `set_input_transition` | `a` rises from `BUF` (1.2, 11.0) and falls in 30 ps with no delay; `b` is 23.6 behind 13.0 early and rises at `0.8 * 6.0` = 4.8, 24.8, late; `d` rises early from `A` (21.2, 8.6) and falls late from `B` (21.3, 13.9), the other two edges in 20 ps with no delay |
| [clock.sdc](clock.sdc) | the clock port driven by `INV` | `clk` rises at 1.6 and falls at 50 + 1.2, behind 11.0 ps; `ckbuf` delays 20.9 and the clock pins lie at 22.5 behind 15.2 ps |
| [clock_ideal.sdc](clock_ideal.sdc) | the clock left ideal, driven by `INV` | nothing: every slack is that of the base file |
| [spef.sdc](spef.sdc) with [spef.spef](spef.spef) | the net of `a` extracted, 3 fF of wire behind 0.01 ohm | `a` at 5.0 fF: 3.0 ps behind 12.5 ps, arrival 23.0 |

In `edges_bounds`, `b` is driven by `BUF` under the early analysis and by
`INV` under the late one, so the two analyses read different cells at one
port, and `d` reads a different arc on each of its driven edges.

### The wire model of the SPEF case

The comparison of `spef` is under the default wire model of `chronos::sta`,
`Elmore`: a wire delays an edge by its Elmore delay and leaves its transition
alone, and every driver, the driving cell of `a` included, reads its tables
at the total capacitance of its net, 5.0 fF here. The oracle is run with its
default delay calculator, `dmp_ceff_elmore`, which loads a driver with the
total capacitance while the resistance of its wire stays a fraction of an
ohm, as `fixtures/reg_to_reg/derates/wire.spef` records. The two differ in
where they charge the wire's Elmore delay of a port net: the oracle adds it
to the port, `chronos::sta` to the load behind it. The resistance of 0.01
ohm keeps that delay, `0.01 ohm * 5.0 fF` = 0.00005 ps, below the 0.0001 ps
of the comparison.

## Reproduce the captures

From the harness's directory, with the `sta` executable of OpenSTA 3.1.0:

```sh
OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- --raw \
    --top driving_cell --lib tests/data/opensta/driving_cell/driving_cell.lib \
    --verilog tests/data/opensta/driving_cell/driving_cell.v \
    --sdc tests/data/opensta/driving_cell/<case>.sdc [--spef tests/data/opensta/driving_cell/spef.spef]
```

`<case>.txt` is the run of `<case>.sdc`; only `spef` reads a SPEF file.
`tests/driving_cell_sta.rs` compares the analysis of each case with its
capture within 0.0001 ps, `clock_ideal` by the slack of every endpoint alone,
and checks the ports by hand against the tables above.
