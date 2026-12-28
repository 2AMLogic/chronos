* Latches with an asynchronous clear or preset for latch_reset.lib: the
* transmission-gate latches of latch.sp with the reset transistors of the
* reset flip-flops of flops_reset.sp and flops_both.sp acting on their
* storage loop, the node a and its inverse b, with Q = !b = a. Terminals in
* skeleton order, then VDD and VSS.
*
* LATHR is LATH, open while E is high, cleared while RN is low: the inverter
* rnb follows RN and its high end pulls a down, as the clear of DFFRN pulls
* the master input node down.
.subckt LATHR E D RN Q VDD VSS
Mpck ekb E VDD VDD pch W=3.2u L=0.18u
Mnck ekb E VSS VSS nch W=2.0u L=0.18u
Mprn rnb RN VDD VDD pch W=2.6u L=0.18u
Mnrn rnb RN VSS VSS nch W=1.6u L=0.18u
Mn1 a E D VSS nch W=2.4u L=0.18u
Mp1 a ekb D VDD pch W=2.6u L=0.18u
Mnr a rnb VSS VSS nch W=6.0u L=0.18u
Mp2 b a VDD VDD pch W=2.6u L=0.18u
Mn2 b a VSS VSS nch W=1.6u L=0.18u
Mp3 fb b VDD VDD pch W=1.0u L=0.18u
Mn3 fb b VSS VSS nch W=0.6u L=0.18u
Mn4 a ekb fb VSS nch W=0.6u L=0.18u
Mp4 a E fb VDD pch W=1.0u L=0.18u
Mp6 Q b VDD VDD pch W=2.6u L=0.18u
Mn6 Q b VSS VSS nch W=1.6u L=0.18u
.ends LATHR

* LATLRP is LATL, open while E is low, cleared while RN is low and preset
* while P is high: the preset pulls b down, as the preset of DFFNP pulls the
* master output down, so Q rises. While both assert, a is held low by the
* clear and b is held low by the preset, whose pull-down is stronger than
* the pull-up of b's inverter: Q stays high and QN low. The preset
* dominates, as the skeleton states.
.subckt LATLRP D RN E P Q QN VDD VSS
Mpck ekb E VDD VDD pch W=3.2u L=0.18u
Mnck ekb E VSS VSS nch W=2.0u L=0.18u
Mprn rnb RN VDD VDD pch W=2.6u L=0.18u
Mnrn rnb RN VSS VSS nch W=1.6u L=0.18u
Mn1 a ekb D VSS nch W=2.4u L=0.18u
Mp1 a E D VDD pch W=2.6u L=0.18u
Mnr a rnb VSS VSS nch W=6.0u L=0.18u
Mp2 b a VDD VDD pch W=2.6u L=0.18u
Mn2 b a VSS VSS nch W=1.6u L=0.18u
Mnb b P VSS VSS nch W=8.0u L=0.18u
Mp3 fb b VDD VDD pch W=1.0u L=0.18u
Mn3 fb b VSS VSS nch W=0.6u L=0.18u
Mn4 a E fb VSS nch W=0.6u L=0.18u
Mp4 a ekb fb VDD pch W=1.0u L=0.18u
Mp6 Q b VDD VDD pch W=2.6u L=0.18u
Mn6 Q b VSS VSS nch W=1.6u L=0.18u
Mp7 QN Q VDD VDD pch W=1.0u L=0.18u
Mn7 QN Q VSS VSS nch W=0.6u L=0.18u
.ends LATLRP
