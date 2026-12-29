* The DFF of flops.sp on default BSIM4 parameters, with a series pair beside
* it on D. With D high the node between the pair charges through an NMOS that
* turns itself off as the node rises, so its current falls only as the
* inverse of the time since D rose, as between the transistors of a stack in
* a transistor-level cell. flops.lib names its terminals.
.model nch nmos level=54
.model pch pmos level=54
.subckt DFF CK D Q VDD VSS
Mpck ckb ck VDD VDD pch W=3.2u L=0.18u
Mnck ckb ck VSS VSS nch W=2.0u L=0.18u
Mn1 a ckb d VSS nch W=2.4u L=0.18u
Mp1 a ck d VDD pch W=2.6u L=0.18u
Mp2 b a VDD VDD pch W=2.6u L=0.18u
Mn2 b a VSS VSS nch W=1.6u L=0.18u
Mp3 fb b VDD VDD pch W=1.0u L=0.18u
Mn3 fb b VSS VSS nch W=0.6u L=0.18u
Mn4 a ck fb VSS nch W=0.6u L=0.18u
Mp4 a ckb fb VDD pch W=1.0u L=0.18u
Mn5 c ck b VSS nch W=2.4u L=0.18u
Mp5 c ckb b VDD pch W=2.6u L=0.18u
Mp6 q c VDD VDD pch W=2.6u L=0.18u
Mn6 q c VSS VSS nch W=1.6u L=0.18u
Mp7 qb q VDD VDD pch W=1.0u L=0.18u
Mn7 qb q VSS VSS nch W=0.6u L=0.18u
Mn8 c ckb qb VSS nch W=0.6u L=0.18u
Mp8 c ck qb VDD pch W=1.6u L=0.18u
Mx1 VDD D x VSS nch W=1.0u L=0.18u
Mx2 x VSS VSS VSS nch W=1.0u L=0.18u
.ends DFF
