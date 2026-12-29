**Comparison: complete.**

OpenSTA delay calculator: `dmp_ceff_elmore`. Clock: as the SDC states it, ideal (no `set_propagated_clock`).

`chronos` annotation: 1143 of 1143 wires with a driver and a load annotated; 1143 `*D_NET` blocks, 1143 matched to those wires; unannotated: none.

`chronos` sections of the SPEF skipped: 0.

Elapsed: SPEF parse 27 ms.
- `chronos` elmore: analysis 64 ms
- `chronos` two-moment: analysis 72 ms
- `chronos` two-moment-ramp: analysis 72 ms
- `chronos` effective-capacitance: analysis 320 ms
- `chronos` effective-capacitance-ramp: analysis 77638 ms
- `chronos` effective-capacitance-ramp-wire: analysis 77074 ms
- OpenSTA, whole process: 1015 ms

OpenSTA annotation:

```text
Found 1 unannotated drivers.
 TIEOFF_one_/LO
Found 0 partially unannotated drivers.
```

OpenSTA warnings and errors: none.

Wire delay on a common net: net `rst_dist_q`, `_1876_/Q` to `_1879_/RESET_B`: `chronos` (elmore) 175.011187 ps rise, 172.304798 ps fall (max); OpenSTA 174.542603 ps on the Rise edge of its worst path through the load.

| Model | Check | Matched | Only `chronos` | Only OpenSTA | Median ps | p95 ps | Max ps |
|---|---|---|---|---|---|---|---|
| elmore | setup | 201 | 0 | 0 | 66.9178 | 78.4448 | 83.4372 |
| elmore | hold | 201 | 0 | 0 | 1.6254 | 5.9034 | 9.4307 |
| elmore | recovery | 202 | 0 | 0 | 71.1337 | 73.9671 | 74.0114 |
| elmore | removal | 202 | 0 | 0 | 76.6075 | 78.0224 | 78.0999 |
| elmore | output late | 41 | 0 | 0 | 54.1511 | 55.4294 | 55.8092 |
| elmore | output early | 41 | 0 | 0 | 0.4569 | 2.2012 | 3.8624 |
| two-moment | setup | 201 | 0 | 0 | 28.6132 | 43.6292 | 49.7720 |
| two-moment | hold | 201 | 0 | 0 | 1.5243 | 4.6884 | 6.5193 |
| two-moment | recovery | 202 | 0 | 0 | 35.0511 | 57.6562 | 60.0877 |
| two-moment | removal | 202 | 0 | 0 | 39.6446 | 59.5884 | 63.1464 |
| two-moment | output late | 41 | 0 | 0 | 33.2476 | 39.3659 | 40.0658 |
| two-moment | output early | 41 | 0 | 0 | 0.2482 | 1.1207 | 2.1420 |
| two-moment-ramp | setup | 201 | 0 | 0 | 66.9178 | 78.4448 | 83.4374 |
| two-moment-ramp | hold | 201 | 0 | 0 | 1.6254 | 5.9034 | 9.4307 |
| two-moment-ramp | recovery | 202 | 0 | 0 | 71.1337 | 73.9671 | 74.0114 |
| two-moment-ramp | removal | 202 | 0 | 0 | 76.6075 | 78.0224 | 78.0999 |
| two-moment-ramp | output late | 41 | 0 | 0 | 54.1513 | 55.4294 | 55.8096 |
| two-moment-ramp | output early | 41 | 0 | 0 | 0.4569 | 2.2012 | 3.8624 |
| effective-capacitance | setup | 201 | 0 | 0 | 65.8815 | 76.5789 | 81.3183 |
| effective-capacitance | hold | 201 | 0 | 0 | 1.6220 | 5.9485 | 8.6105 |
| effective-capacitance | recovery | 202 | 0 | 0 | 66.1471 | 66.6181 | 66.6381 |
| effective-capacitance | removal | 202 | 0 | 0 | 21.9207 | 41.5545 | 41.6012 |
| effective-capacitance | output late | 41 | 0 | 0 | 52.5114 | 53.1358 | 53.3930 |
| effective-capacitance | output early | 41 | 0 | 0 | 0.2649 | 1.2826 | 2.2283 |
| effective-capacitance-ramp | setup | 201 | 0 | 0 | 65.8716 | 76.5164 | 81.2417 |
| effective-capacitance-ramp | hold | 201 | 0 | 0 | 1.6173 | 5.9519 | 8.6096 |
| effective-capacitance-ramp | recovery | 202 | 0 | 0 | 66.1471 | 66.6181 | 66.6381 |
| effective-capacitance-ramp | removal | 202 | 0 | 0 | 21.9207 | 41.5545 | 41.6012 |
| effective-capacitance-ramp | output late | 41 | 0 | 0 | 52.5114 | 53.1358 | 53.3930 |
| effective-capacitance-ramp | output early | 41 | 0 | 0 | 0.2649 | 1.2826 | 2.2283 |
| effective-capacitance-ramp-wire | setup | 201 | 0 | 0 | 65.8716 | 76.5165 | 81.2418 |
| effective-capacitance-ramp-wire | hold | 201 | 0 | 0 | 1.6173 | 5.9519 | 8.6096 |
| effective-capacitance-ramp-wire | recovery | 202 | 0 | 0 | 66.1471 | 66.6181 | 66.6381 |
| effective-capacitance-ramp-wire | removal | 202 | 0 | 0 | 21.9207 | 41.5545 | 41.6012 |
| effective-capacitance-ramp-wire | output late | 41 | 0 | 0 | 52.5114 | 53.1358 | 53.3930 |
| effective-capacitance-ramp-wire | output early | 41 | 0 | 0 | 0.2649 | 1.2826 | 2.2283 |

Unmatched endpoints: none.
