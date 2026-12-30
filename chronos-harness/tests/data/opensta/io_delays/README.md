# I/O delays on multiple clock edges

A single BUF drives `out1` from `in1` in [io_delays.v](io_delays.v).
Both physical clocks have a 100 ps period. A rises at 8 ps and falls at
41 ps. B rises at 14 ps and falls at 71 ps. The captures use the repository's
typical `chronos_test_stdcells.lib`, OpenSTA 3.1.0 from the
[pinned image](../README.md), and an Intel Xeon Platinum 8488C host.

## Which delays survive a command

[matrix.txt](matrix.txt) pairs the commands executed on each port with the
delay lines from its actual `write_sdc` export. Both ports start each case
with a 5 ps delay against the rise of `c` and a 7 ps additive delay against
the rise of `spare`. The final command sets the falling **data** maximum
to 3 ps.

| Final reference | Without `-add_delay` | With `-add_delay` |
| --- | --- | --- |
| Rise of `c` | Only `c` remains. Its fall/max becomes 3 ps. Its other three values stay at 5 ps. | Both references remain. The larger fall/max of 5 ps wins. |
| Rise of `v` | Only `v` fall/max remains. | Both original references and `v` fall/max remain. |
| Fall of `c` | Only the new falling-clock reference's fall/max remains. | Both original references and the falling-clock reference's fall/max remain. |

## Which paths are timed

[shared.sdc](shared.sdc) constrains both data transitions against the rise of A
at the input and its fall at the output. B adds a falling-clock launch and a
rising-clock capture for rising data under min and falling data under max.
The other files add commands to these constraints. In the table each clock
pair gives the launch and capture edges, followed by slack in ps, rounded
to the nearest ps. The reports retain six decimal places.

| Case | Min | Max |
| --- | --- | --- |
| shared | B↓ → B↑, 43 | A↑ → B↑, −66 |
| grouped, asynchronous A and B | B↓ → B↑, 43 | B↓ → B↑, −49 |
| uncertain, 180 ps setup uncertainty from B to A | B↓ → B↑, 43 | B↓ → A↓, −165 |
| propagated, same uncertainty and propagated clocks | B↓ → B↑, 40 | B↓ → A↓, −163 |
| excepted, same uncertainty plus a false path from B↓ to A↓ | B↓ → B↑, 43 | A↑ → B↑, −66 |
| rise, only rising data from A to A | A↑ → A↓, 107 | A↑ → A↓, −7 |
| fall, only falling data | A↑ → A↓, 102 | A↑ → B↑, −66 |
| replacement, both ports given a new fall/max value | No path | B↑ → B↓, 35 |
| opposite, both clock edges of B compete | B↓ → B↑, 43 | B↑ → B↓, −80 |

In the uncertain case, the winning max path launches on B's falling edge
with 13 ps of latency and captures on A's falling edge with 12 ps. Propagating
the clocks leaves the source latencies of 4 ps and 5 ps respectively.

[The tests](../../../io_delays_sta.rs) compare timed endpoints, data edges,
clock references, arrival, requirement and slack to within 0.0001 ps. They
also compare the buffer input's through-slack, time the actual export
[shared.export.sdc](shared.export.sdc), and compare the slow and fast
corners with standalone runs.

## Reproduce

From the repository root, with `OPENSTA_BIN` set to the `sta` executable
named above, run the following commands. The captures omit the startup banner and blank report lines.

```sh
dir=chronos-harness/tests/data/opensta/io_delays
"$OPENSTA_BIN" -no_init -exit "$dir/matrix.tcl" | sed -n '/^CASE /,$p' > "$dir/matrix.txt"
for case in shared grouped uncertain propagated excepted rise fall replacement opposite; do
    CASE="$case" "$OPENSTA_BIN" -no_init -exit "$dir/capture.tcl" |
        awk '/^CHRONOS_DESIGN/{report=1} report && NF' > "$dir/$case.txt"
done
cargo test -p chronos-harness --test io_delays_sta
```
