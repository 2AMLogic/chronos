# `_1876_/RESET_B` to `_1876_/Q`, output Fall

| Model | Input slew ps | Load used | `Rd` kΩ | `t0` ps | `Tr` ps | `Cd` fF | `Cs` fF | Delay table segment fF | Transition table segment fF | Delay ps | Slew ps |
|---|---|---|---|---|---|---|---|---|---|---|---|
| `elmore` | 150.000 | total | — | — | — | 892.5874 | 892.5874 | 65.8824 to 174.8760 | 65.8824 to 174.8760 | 3328.066 | 4104.104 |
| `two-moment` | 150.000 | total | — | — | — | 892.5874 | 892.5874 | 65.8824 to 174.8760 | 65.8824 to 174.8760 | 3328.066 | 4104.104 |
| `two-moment-ramp` | 150.000 | total | — | — | — | 892.5874 | 892.5874 | 65.8824 to 174.8760 | 65.8824 to 174.8760 | 3328.066 | 4104.104 |
| `effective-capacitance` | 150.000 | converged | 4.954435 | 0.000 | 0.000 | 883.7286 | 911.5358 | 65.8824 to 174.8760 | 65.8824 to 174.8760 | 3297.643 | 4191.035 |
| `effective-capacitance-ramp` | 150.000 | converged | 4.954435 | 262.785 | 0.000 | 883.7286 | 911.5358 | 65.8824 to 174.8760 | 65.8824 to 174.8760 | 3297.643 | 4191.035 |
| `effective-capacitance-ramp-wire` | 150.000 | converged | 4.954435 | 262.785 | 0.000 | 883.7286 | 911.5358 | 65.8824 to 174.8760 | 65.8824 to 174.8760 | 3297.643 | 4191.035 |

Net: 892.5874 fF in total; pi model `C1` 216.7664 fF, `R` 182.250 Ω, `C2` 675.8209 fF.

OpenSTA `report_dcalc`:

```text
Library: sky130_fd_sc_hd__tt_025C_1v80
Cell: sky130_fd_sc_hd__dfrtp_1
Arc sense: positive_unate
Arc type: Reg Set/Clr
RESET_B v -> Q v
Pi model C2=0.216766 Rpi=0.182250 C1=0.675821, Ceff=0.869449
P = 1.000000 V = 1.800000 T = 25.000000
------- input_net_transition = 0.150109
|       total_output_net_capacitance = 0.869449
|        0.065882     0.174876
v      --------------------
0.122474 | 0.475951     0.850254
0.282311 | 0.551925     0.926217
Table value = 3.248655
PVT scale factor = 1.000000
Delay = 3.248655

------- input_net_transition = 0.150109
|       total_output_net_capacitance = 0.869449
|        0.065882     0.174876
v      --------------------
0.122474 | 0.311341     0.811499
0.282311 | 0.311515     0.810973
Table value = 3.997945
PVT scale factor = 1.000000
Slew = 3.997945
Driver waveform slew = 4180.461426

.............................................
```
