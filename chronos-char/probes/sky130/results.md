# SKY130 HD probe: one run

The record of one run of `scripts/sky130-char-probe.sh`
([what it compares](README.md)). The wall time was measured on a shared host
under the load stated below, with the workspace tests running beside the
probe for part of it; it is not a speed claim. The flip-flop takes nearly all
of it.

## Run record

```text
command: scripts/sky130-char-probe.sh
chronos: a0702c1b29002020a90ddec96e76041d01f94e53
cells: google/skywater-pdk-libs-sky130_fd_sc_hd@ac7fb61f06e6470b94e8afdf7c25268f62fbd7b1
models: google/skywater-pdk-libs-sky130_fd_pr@f62031a1be9aefe902d6d54cddd6f59b57627436
liberty: sky130_fd_sc_hd__tt_025C_1v80.lib sha256 ec0e1067a35c8bf20b11e58d1e8ac53326067e4dac84a125cc1b917a3518d0d9
ngspice: ngspice-47
rustc: rustc 1.101.0 (4fe83d837 2026-12-22), cargo: cargo 1.101.0 (6b5fa4792 2026-12-16), profile: release
host: Linux 6.17.0-1019-aws x86_64 GNU/Linux, Intel(R) Xeon(R) Platinum 8488C, 16 cpus
OMP_THREAD_LIMIT: 1
load average at start: 60.61 56.21 52.66
inv_1: characterized in 15 s
nand2_1: characterized in 15 s
dfxtp_1: characterized in 2156 s
wall time of characterization and comparison: 2188 s
load average at end: 41.73 43.36 52.79
```

## Report

Difference is measured minus published. Times are in ps, capacitance in fF, leakage in pW.

### Delay and output slew

| cell | arc | quantity | input slew | load | reference point | measured | published | difference |
|---|---|---|---:|---:|---|---:|---:|---:|
| inv_1 | A→Y | delay, output rise | 23.0506 | 3.56533 | exact | 43.54 | 43.93 | -0.39 |
| inv_1 | A→Y | delay, output rise | 23.0506 | 25.4232 | exact | 189.37 | 167.95 | +21.43 |
| inv_1 | A→Y | delay, output rise | 122.474 | 3.56533 | exact | 89.22 | 84.70 | +4.51 |
| inv_1 | A→Y | delay, output rise | 122.474 | 25.4232 | exact | 235.89 | 211.34 | +24.55 |
| inv_1 | A→Y | delay, output fall | 23.0506 | 3.56533 | exact | 23.57 | 29.94 | -6.36 |
| inv_1 | A→Y | delay, output fall | 23.0506 | 25.4232 | exact | 85.95 | 103.07 | -17.12 |
| inv_1 | A→Y | delay, output fall | 122.474 | 3.56533 | exact | 45.06 | 58.00 | -12.94 |
| inv_1 | A→Y | delay, output fall | 122.474 | 25.4232 | exact | 123.14 | 141.79 | -18.65 |
| inv_1 | A→Y | slew, output rise | 23.0506 | 3.56533 | exact | 38.36 | 39.37 | -1.01 |
| inv_1 | A→Y | slew, output rise | 23.0506 | 25.4232 | exact | 240.67 | 215.91 | +24.77 |
| inv_1 | A→Y | slew, output rise | 122.474 | 3.56533 | exact | 50.57 | 54.27 | -3.71 |
| inv_1 | A→Y | slew, output rise | 122.474 | 25.4232 | exact | 240.67 | 216.16 | +24.51 |
| inv_1 | A→Y | slew, output fall | 23.0506 | 3.56533 | exact | 15.63 | 21.40 | -5.77 |
| inv_1 | A→Y | slew, output fall | 23.0506 | 25.4232 | exact | 95.77 | 118.57 | -22.80 |
| inv_1 | A→Y | slew, output fall | 122.474 | 3.56533 | exact | 35.32 | 40.83 | -5.51 |
| inv_1 | A→Y | slew, output fall | 122.474 | 25.4232 | exact | 99.77 | 120.78 | -21.01 |
| nand2_1 | A→Y | delay, output rise | 23.0506 | 3.46659 | exact | 45.25 | 48.75 | -3.50 |
| nand2_1 | A→Y | delay, output rise | 23.0506 | 24.0345 | exact | 182.86 | 177.29 | +5.57 |
| nand2_1 | A→Y | delay, output rise | 122.474 | 3.46659 | exact | 90.59 | 91.40 | -0.80 |
| nand2_1 | A→Y | delay, output rise | 122.474 | 24.0345 | exact | 229.15 | 220.61 | +8.54 |
| nand2_1 | A→Y | delay, output fall | 23.0506 | 3.46659 | exact | 32.35 | 40.34 | -7.99 |
| nand2_1 | A→Y | delay, output fall | 23.0506 | 24.0345 | exact | 124.73 | 144.71 | -19.98 |
| nand2_1 | A→Y | delay, output fall | 122.474 | 3.46659 | exact | 57.46 | 69.81 | -12.36 |
| nand2_1 | A→Y | delay, output fall | 122.474 | 24.0345 | exact | 158.94 | 179.43 | -20.49 |
| nand2_1 | A→Y | slew, output rise | 23.0506 | 3.46659 | exact | 39.83 | 43.84 | -4.00 |
| nand2_1 | A→Y | slew, output rise | 23.0506 | 24.0345 | exact | 230.21 | 225.74 | +4.47 |
| nand2_1 | A→Y | slew, output rise | 122.474 | 3.46659 | exact | 51.41 | 55.82 | -4.41 |
| nand2_1 | A→Y | slew, output rise | 122.474 | 24.0345 | exact | 230.21 | 224.28 | +5.92 |
| nand2_1 | A→Y | slew, output fall | 23.0506 | 3.46659 | exact | 25.79 | 34.54 | -8.75 |
| nand2_1 | A→Y | slew, output fall | 23.0506 | 24.0345 | exact | 146.31 | 172.35 | -26.04 |
| nand2_1 | A→Y | slew, output fall | 122.474 | 3.46659 | exact | 43.66 | 50.33 | -6.68 |
| nand2_1 | A→Y | slew, output fall | 122.474 | 24.0345 | exact | 147.02 | 174.44 | -27.43 |
| nand2_1 | B→Y | delay, output rise | 23.0506 | 3.46659 | exact | 52.48 | 55.60 | -3.12 |
| nand2_1 | B→Y | delay, output rise | 23.0506 | 24.0345 | exact | 189.24 | 182.29 | +6.95 |
| nand2_1 | B→Y | delay, output rise | 122.474 | 3.46659 | exact | 99.43 | 100.28 | -0.85 |
| nand2_1 | B→Y | delay, output rise | 122.474 | 24.0345 | exact | 236.31 | 227.08 | +9.23 |
| nand2_1 | B→Y | delay, output fall | 23.0506 | 3.46659 | exact | 35.50 | 44.70 | -9.21 |
| nand2_1 | B→Y | delay, output fall | 23.0506 | 24.0345 | exact | 127.71 | 148.98 | -21.27 |
| nand2_1 | B→Y | delay, output fall | 122.474 | 3.46659 | exact | 59.45 | 72.05 | -12.60 |
| nand2_1 | B→Y | delay, output fall | 122.474 | 24.0345 | exact | 158.56 | 181.27 | -22.71 |
| nand2_1 | B→Y | slew, output rise | 23.0506 | 3.46659 | exact | 45.85 | 50.12 | -4.26 |
| nand2_1 | B→Y | slew, output rise | 23.0506 | 24.0345 | exact | 236.57 | 229.10 | +7.47 |
| nand2_1 | B→Y | slew, output rise | 122.474 | 3.46659 | exact | 54.12 | 59.01 | -4.89 |
| nand2_1 | B→Y | slew, output rise | 122.474 | 24.0345 | exact | 236.57 | 229.19 | +7.38 |
| nand2_1 | B→Y | slew, output fall | 23.0506 | 3.46659 | exact | 25.80 | 34.31 | -8.51 |
| nand2_1 | B→Y | slew, output fall | 23.0506 | 24.0345 | exact | 146.31 | 172.15 | -25.84 |
| nand2_1 | B→Y | slew, output fall | 122.474 | 3.46659 | exact | 37.56 | 44.09 | -6.53 |
| nand2_1 | B→Y | slew, output fall | 122.474 | 24.0345 | exact | 146.83 | 174.78 | -27.94 |
| dfxtp_1 | CLK→Q | delay, output rise | 10 | 3.43455 | exact | 180.63 | 291.29 | -110.65 |
| dfxtp_1 | CLK→Q | delay, output rise | 10 | 23.5923 | exact | 315.65 | 421.80 | -106.15 |
| dfxtp_1 | CLK→Q | delay, output rise | 500 | 3.43455 | interp. | 268.61 | 423.14 | -154.53 |
| dfxtp_1 | CLK→Q | delay, output rise | 500 | 23.5923 | interp. | 403.61 | 553.58 | -149.97 |
| dfxtp_1 | CLK→Q | delay, output fall | 10 | 3.43455 | exact | 157.36 | 281.41 | -124.05 |
| dfxtp_1 | CLK→Q | delay, output fall | 10 | 23.5923 | exact | 218.63 | 354.88 | -136.26 |
| dfxtp_1 | CLK→Q | delay, output fall | 500 | 3.43455 | interp. | 241.20 | 409.58 | -168.38 |
| dfxtp_1 | CLK→Q | delay, output fall | 500 | 23.5923 | interp. | 302.46 | 483.05 | -180.59 |
| dfxtp_1 | CLK→Q | slew, output rise | 10 | 3.43455 | exact | 38.41 | 47.51 | -9.10 |
| dfxtp_1 | CLK→Q | slew, output rise | 10 | 23.5923 | exact | 224.24 | 228.11 | -3.88 |
| dfxtp_1 | CLK→Q | slew, output rise | 500 | 3.43455 | interp. | 38.42 | 47.48 | -9.06 |
| dfxtp_1 | CLK→Q | slew, output rise | 500 | 23.5923 | interp. | 224.24 | 228.26 | -4.03 |
| dfxtp_1 | CLK→Q | slew, output fall | 10 | 3.43455 | exact | 20.50 | 30.52 | -10.01 |
| dfxtp_1 | CLK→Q | slew, output fall | 10 | 23.5923 | exact | 91.12 | 114.10 | -22.97 |
| dfxtp_1 | CLK→Q | slew, output fall | 500 | 3.43455 | interp. | 20.52 | 30.47 | -9.95 |
| dfxtp_1 | CLK→Q | slew, output fall | 500 | 23.5923 | interp. | 91.13 | 113.85 | -22.72 |

### Input capacitance

| cell | pin | measured | published `capacitance` | difference | published rise | published fall |
|---|---|---:|---:|---:|---:|---:|
| inv_1 | A | 2.179 | 2.302 | -0.123 | 2.390 | 2.214 |
| nand2_1 | A | 2.179 | 2.315 | -0.136 | 2.375 | 2.254 |
| nand2_1 | B | 2.153 | 2.324 | -0.171 | 2.428 | 2.220 |
| dfxtp_1 | CLK | 1.404 | 1.794 | -0.390 | 1.877 | 1.712 |
| dfxtp_1 | D | 1.133 | 1.678 | -0.545 | 1.674 | 1.681 |

### Leakage

| cell | state | measured | published | difference |
|---|---|---:|---:|---:|
| inv_1 | `A` | 1.507 | 10.457 | -8.951 |
| inv_1 | `!A` | 0.201 | 0.196 | +0.005 |
| inv_1 | mean of 2 states | 0.854 | 5.327 | -4.473 |
| nand2_1 | `!A&B` | 0.196 | 0.280 | -0.084 |
| nand2_1 | `!A&!B` | 0.059 | 0.030 | +0.029 |
| nand2_1 | `A&B` | 3.014 | 7.942 | -4.929 |
| nand2_1 | `A&!B` | 0.199 | 0.220 | -0.021 |
| nand2_1 | mean of 4 states | 0.867 | 2.118 | -1.251 |
| dfxtp_1 | `CLK&D&!Q` | 18.012 | 9.126 | +8.886 |
| dfxtp_1 | `!CLK&!D&!Q` | 13.408 | 8.052 | +5.356 |
| dfxtp_1 | `CLK&!D&Q` | 8.975 | 8.468 | +0.507 |
| dfxtp_1 | `!CLK&D&Q` | 13.544 | 8.149 | +5.395 |
| dfxtp_1 | `!CLK&D&!Q` | 18.127 | 9.230 | +8.897 |
| dfxtp_1 | `CLK&!D&!Q` | 8.826 | 8.047 | +0.780 |
| dfxtp_1 | `CLK&D&Q` | 18.152 | 8.041 | +10.111 |
| dfxtp_1 | `!CLK&!D&Q` | 9.064 | 8.397 | +0.667 |
| dfxtp_1 | mean of 8 states | 13.514 | 8.439 | +5.075 |

### Setup and hold of dfxtp_1 against CLK rise

| check | data edge | clock slew | data slew | reference point | measured | published | difference |
|---|---|---:|---:|---|---:|---:|---:|
| setup | D rise | 10 | 10 | exact | 34.00 | 50.83 | -16.83 |
| setup | D rise | 10 | 500 | exact | 119.00 | 164.96 | -45.96 |
| setup | D rise | 500 | 10 | exact | 7.50 | -18.13 | +25.63 |
| setup | D rise | 500 | 500 | exact | 75.50 | 83.79 | -8.29 |
| setup | D fall | 10 | 10 | exact | 76.00 | 103.32 | -27.32 |
| setup | D fall | 10 | 500 | exact | 281.50 | 318.76 | -37.26 |
| setup | D fall | 500 | 10 | exact | 6.50 | -10.81 | +17.31 |
| setup | D fall | 500 | 500 | exact | 208.50 | 199.75 | +8.75 |
| hold | D rise | 10 | 10 | exact | -19.50 | -28.52 | +9.02 |
| hold | D rise | 10 | 500 | exact | -88.00 | -131.66 | +43.66 |
| hold | D rise | 500 | 10 | exact | -0.50 | 35.56 | -36.06 |
| hold | D rise | 500 | 500 | exact | -62.00 | -60.26 | -1.74 |
| hold | D fall | 10 | 10 | exact | -34.50 | -46.83 | +12.33 |
| hold | D fall | 10 | 500 | exact | -224.50 | -251.29 | +26.79 |
| hold | D fall | 500 | 10 | exact | 30.50 | 63.64 | -33.14 |
| hold | D fall | 500 | 500 | exact | -162.50 | -140.82 | -21.68 |
