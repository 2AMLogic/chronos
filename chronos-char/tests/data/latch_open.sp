* A latch that never closes, for latch_open.lib: the input gate of LATH
* with its gates tied to the rails, so it passes D to node a whatever E
* does, and no storage loop. The output follows the data at all times.
.subckt LATOPEN E D Q VDD VSS
Mn1 a VDD D VSS nch W=2.4u L=0.18u
Mp1 a VSS D VDD pch W=2.6u L=0.18u
Mp2 b a VDD VDD pch W=2.6u L=0.18u
Mn2 b a VSS VSS nch W=1.6u L=0.18u
Mp6 Q b VDD VDD pch W=2.6u L=0.18u
Mn6 Q b VSS VSS nch W=1.6u L=0.18u
.ends LATOPEN
