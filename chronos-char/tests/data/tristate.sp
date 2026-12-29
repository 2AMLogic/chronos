* Tri-state buffer and inverter. Terminals in tristate.lib order, then VDD
* and VSS. EBUF drives while EN is high, EINV while ENB is low.
.subckt EBUF A EN Y VDD VSS
Mn1 an A VSS VSS nch W=1.6u L=0.18u
Mp1 an A VDD VDD pch W=2.6u L=0.18u
Mn2 enb EN VSS VSS nch W=1.6u L=0.18u
Mp2 enb EN VDD VDD pch W=2.6u L=0.18u
Mp3 p an VDD VDD pch W=5.2u L=0.18u
Mp4 Y enb p VDD pch W=5.2u L=0.18u
Mn4 Y EN n VSS nch W=3.2u L=0.18u
Mn3 n an VSS VSS nch W=3.2u L=0.18u
.ends EBUF

.subckt EINV A ENB Y VDD VSS
Mn1 en ENB VSS VSS nch W=1.6u L=0.18u
Mp1 en ENB VDD VDD pch W=2.6u L=0.18u
Mp2 p A VDD VDD pch W=5.2u L=0.18u
Mp3 Y ENB p VDD pch W=5.2u L=0.18u
Mn3 Y en n VSS nch W=3.2u L=0.18u
Mn2 n A VSS VSS nch W=3.2u L=0.18u
.ends EINV
