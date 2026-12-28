# `set_disable_timing`

Two designs written for this repository (MIT licensed), on the cells of
`fixtures/chronos_test_stdcells.lib`: `two_path.v`, combinational paths from
`a` and `b` beside a two-flop pipeline with a buffered capture clock, and
`feedback.v`, a loop of two NAND gates. Each `<design>.<case>.sdc` is one complete constraint
file and `<design>.<case>.txt` is what OpenSTA 3.1.0 printed for it, captured
with the `sta` executable of the public `openroad/orfs` image
`sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b`,
run as an external program. From the repository root:

```sh
D=chronos-harness/tests/data/opensta/disable_timing
for sdc in "$D"/*.sdc; do
  name=$(basename "$sdc" .sdc)
  top=${name%%.*}
  OPENSTA_BIN=/path/to/sta cargo run -p chronos-harness --example sta_report -- \
    --top "$top" --lib fixtures/chronos_test_stdcells.lib \
    --verilog "$D/$top.v" --sdc "$sdc" --raw > "$D/$name.txt"
done
```

`tests/disable_timing_sta.rs` compares `chronos::sta` with each report, every
clock, endpoint and path within 0.0001 ps.

| Case | Command | What is gone against `two_path.none` |
|---|---|---|
| `instance` | `[get_cells u1]` | every path through `u1` |
| `flop_instance` | `[get_cells ff1]` | the clock-to-output arc: `ff1` to `ff2/D`. The checks of `ff1` stay |
| `arc` | `-from A -to ZN [get_cells u1]` | the paths from `a` through `u1`, not those from `b` |
| `check` | `-from CK -to D [get_cells ff2]` | the checks at `ff2/D` |
| `clock_to_output` | `-from CK -to Q [get_cells ff1]` | `ff1` to `ff2/D` |
| `input_pin` | `[get_pins u1/A]` | the paths from `a` through `u1` |
| `output_pin` | `[get_pins u1/ZN]` | every path through `u1`; `u4` still sees the transition of `u1/ZN` |
| `data_pin` | `[get_pins ff2/D]` | nothing: no arc leaves the pin |
| `clock_pin` | `[get_pins ff2/CK]` | the checks at `ff2/D` and the path from `ff2` |
| `input_port` | `[get_ports a]` | every path from `a`; `u1/A` gets no transition |
| `clock_port` | `[get_ports clk]` | every clocked path |
| `output_port` | `[get_ports y]` | nothing: no arc leaves the port |
| `clock_buffer` | `[get_cells ckbuf]` | the clock of `ff2`: its checks and its path |

## The loop

`feedback.cut` disables the arc from `u2/A` to `u2/ZN`, which leaves the path
from `b` alone. Without that line the design is a loop, which `chronos` reports
as an error naming its pins; the oracle breaks a loop by a choice of its own,
so that run is not captured.

Disabling the other arc, `-from B -to ZN [get_cells u1]`, is where the two
differ. `chronos::sta` then times the path from `a` through both gates. The
`sta` program above still finds a loop through the disabled arc, also cuts the
arc from `u2/A` (its `report_disabled_edges` lists both), and times no path
from `a`. The test checks `chronos::sta` alone there.
