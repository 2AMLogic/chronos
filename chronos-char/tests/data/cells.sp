* Terminals in demo.lib order, then VDD and VSS.
.subckt INV A Y VDD VSS
Mn Y A VSS VSS nch W=1.6u L=0.18u
Mp Y A VDD VDD pch W=2.6u L=0.18u
.ends INV

.subckt NAND2 A B Y VDD VSS
Mn1 Y A mid VSS nch W=2.8u L=0.18u
Mn2 mid B VSS VSS nch W=2.8u L=0.18u
Mp1 Y A VDD VDD pch W=2.6u L=0.18u
Mp2 Y B VDD VDD pch W=2.6u L=0.18u
.ends NAND2
