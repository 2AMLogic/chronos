* D latches for latch.lib: transmission-gate latches built like the master
* stage of the flip-flops in flops.sp, with an output inverter. Terminals in
* skeleton order, then VDD and VSS.
*
* The input transmission gate passes D to node a while the enable has it
* open; the inverter b and the weak feedback inverter fb close the storage
* loop through the feedback gate while the enable has it closed. Q = !b = a.
*
* LATH is open while E is high: the input gate is driven by E and the
* feedback gate by ekb, the inverse of E.
.subckt LATH E D Q VDD VSS
Mpck ekb E VDD VDD pch W=3.2u L=0.18u
Mnck ekb E VSS VSS nch W=2.0u L=0.18u
Mn1 a E D VSS nch W=2.4u L=0.18u
Mp1 a ekb D VDD pch W=2.6u L=0.18u
Mp2 b a VDD VDD pch W=2.6u L=0.18u
Mn2 b a VSS VSS nch W=1.6u L=0.18u
Mp3 fb b VDD VDD pch W=1.0u L=0.18u
Mn3 fb b VSS VSS nch W=0.6u L=0.18u
Mn4 a ekb fb VSS nch W=0.6u L=0.18u
Mp4 a E fb VDD pch W=1.0u L=0.18u
Mp6 Q b VDD VDD pch W=2.6u L=0.18u
Mn6 Q b VSS VSS nch W=1.6u L=0.18u
.ends LATH

* LATL is open while E is low, the master stage of DFF as it stands, with
* the gates of the two transmission gates swapped. QN is Q through an
* inverter.
.subckt LATL D E Q QN VDD VSS
Mpck ekb E VDD VDD pch W=3.2u L=0.18u
Mnck ekb E VSS VSS nch W=2.0u L=0.18u
Mn1 a ekb D VSS nch W=2.4u L=0.18u
Mp1 a E D VDD pch W=2.6u L=0.18u
Mp2 b a VDD VDD pch W=2.6u L=0.18u
Mn2 b a VSS VSS nch W=1.6u L=0.18u
Mp3 fb b VDD VDD pch W=1.0u L=0.18u
Mn3 fb b VSS VSS nch W=0.6u L=0.18u
Mn4 a E fb VSS nch W=0.6u L=0.18u
Mp4 a ekb fb VDD pch W=1.0u L=0.18u
Mp6 Q b VDD VDD pch W=2.6u L=0.18u
Mn6 Q b VSS VSS nch W=1.6u L=0.18u
Mp7 QN Q VDD VDD pch W=1.0u L=0.18u
Mn7 QN Q VSS VSS nch W=0.6u L=0.18u
.ends LATL
