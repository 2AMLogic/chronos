* Ideal voltage-controlled switches and linear capacitors, for the power
* checks: no gate charge, no junction or overlap capacitances, and a dead
* band between 40 % and 67 % of a 1.2 V supply in which neither switch of
* an output is on, so no short-circuit current can flow. An output charges
* through 1 kohm and reaches the rail long before the settling time ends.
* SNAND2 adds three resistive paths from the supply to ground, each gated
* by 1 ohm switches: 10k while A is high, 20k while B is high and 40k while
* both are high. Their off resistance is 1G.
.model sw_n SW(RON=1k ROFF=1G VT=0.8 VH=0.01)
.model sw_p SW(RON=1k ROFF=1G VT=0.8 VH=0.01)
.model sw_l SW(RON=1 ROFF=1G VT=0.8 VH=0.01)

* An inverter with 10 fF inside the cell at the output and 2 fF at the input.
.subckt SINV A Y VDD VSS
Cin A VSS 2f
Ci Y VSS 10f
Sn Y VSS A VSS sw_n
Sp VDD Y VDD A sw_p
.ends SINV

.subckt SNAND2 A B Y VDD VSS
CinA A VSS 2f
CinB B VSS 2f
Ci Y VSS 5f
Sn1 Y m1 A VSS sw_n
Sn2 m1 VSS B VSS sw_n
Sp1 VDD Y VDD A sw_p
Sp2 VDD Y VDD B sw_p
Ra VDD na 10k
Sa na VSS A VSS sw_l
Rb VDD nb 20k
Sb nb VSS B VSS sw_l
Rab VDD nab 40k
Sab1 nab nm A VSS sw_l
Sab2 nm VSS B VSS sw_l
.ends SNAND2
