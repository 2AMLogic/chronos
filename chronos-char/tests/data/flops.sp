* Flip-flops for flops.lib: transmission-gate master-slave D flip-flops
* with the inverting clock made on the cell. Terminals in skeleton order,
* then VDD and VSS. DFF captures on the rising edge of CK and DFFN on the
* falling edge, with the clock connections of the transmission gates swapped.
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
.ends DFF

.subckt DFFN D CK Q QN VDD VSS
Mpck ckb ck VDD VDD pch W=3.2u L=0.18u
Mnck ckb ck VSS VSS nch W=2.0u L=0.18u
Mn1 a ck d VSS nch W=2.4u L=0.18u
Mp1 a ckb d VDD pch W=2.6u L=0.18u
Mp2 b a VDD VDD pch W=2.6u L=0.18u
Mn2 b a VSS VSS nch W=1.6u L=0.18u
Mp3 fb b VDD VDD pch W=1.0u L=0.18u
Mn3 fb b VSS VSS nch W=0.6u L=0.18u
Mn4 a ckb fb VSS nch W=0.6u L=0.18u
Mp4 a ck fb VDD pch W=1.0u L=0.18u
Mn5 c ckb b VSS nch W=2.4u L=0.18u
Mp5 c ck b VDD pch W=2.6u L=0.18u
Mp6 q c VDD VDD pch W=2.6u L=0.18u
Mn6 q c VSS VSS nch W=1.6u L=0.18u
Mp7 QN q VDD VDD pch W=1.0u L=0.18u
Mn7 QN q VSS VSS nch W=0.6u L=0.18u
Mn8 c ck QN VSS nch W=0.6u L=0.18u
Mp8 c ckb QN VDD pch W=1.6u L=0.18u
.ends DFFN

* DFF with a large capacitor on its master input: its setup time exceeds
* the search limit of the test.
.subckt DFFSLOW CK D Q VDD VSS
Mpck ckb ck VDD VDD pch W=3.2u L=0.18u
Mnck ckb ck VSS VSS nch W=2.0u L=0.18u
Mn1 a ckb d VSS nch W=2.4u L=0.18u
Mp1 a ck d VDD pch W=2.6u L=0.18u
Cload a VSS 40f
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
.ends DFFSLOW

* DFF behind a delayed internal clock: eight inverters on CK move every
* capture edge some 200 ps later, so no setup margin down to the search
* limit of the test fails.
.subckt DFFLATE CK D Q VDD VSS
Mpd0 cki1 ck VDD VDD pch W=2.6u L=0.18u
Mnd0 cki1 ck VSS VSS nch W=1.6u L=0.18u
Mpd1 cki2 cki1 VDD VDD pch W=2.6u L=0.18u
Mnd1 cki2 cki1 VSS VSS nch W=1.6u L=0.18u
Mpd2 cki3 cki2 VDD VDD pch W=2.6u L=0.18u
Mnd2 cki3 cki2 VSS VSS nch W=1.6u L=0.18u
Mpd3 cki4 cki3 VDD VDD pch W=2.6u L=0.18u
Mnd3 cki4 cki3 VSS VSS nch W=1.6u L=0.18u
Mpd4 cki5 cki4 VDD VDD pch W=2.6u L=0.18u
Mnd4 cki5 cki4 VSS VSS nch W=1.6u L=0.18u
Mpd5 cki6 cki5 VDD VDD pch W=2.6u L=0.18u
Mnd5 cki6 cki5 VSS VSS nch W=1.6u L=0.18u
Mpd6 cki7 cki6 VDD VDD pch W=2.6u L=0.18u
Mnd6 cki7 cki6 VSS VSS nch W=1.6u L=0.18u
Mpd7 cki cki7 VDD VDD pch W=2.6u L=0.18u
Mnd7 cki cki7 VSS VSS nch W=1.6u L=0.18u
Mpck ckb cki VDD VDD pch W=3.2u L=0.18u
Mnck ckb cki VSS VSS nch W=2.0u L=0.18u
Mn1 a ckb d VSS nch W=2.4u L=0.18u
Mp1 a cki d VDD pch W=2.6u L=0.18u
Mp2 b a VDD VDD pch W=2.6u L=0.18u
Mn2 b a VSS VSS nch W=1.6u L=0.18u
Mp3 fb b VDD VDD pch W=1.0u L=0.18u
Mn3 fb b VSS VSS nch W=0.6u L=0.18u
Mn4 a cki fb VSS nch W=0.6u L=0.18u
Mp4 a ckb fb VDD pch W=1.0u L=0.18u
Mn5 c cki b VSS nch W=2.4u L=0.18u
Mp5 c ckb b VDD pch W=2.6u L=0.18u
Mp6 q c VDD VDD pch W=2.6u L=0.18u
Mn6 q c VSS VSS nch W=1.6u L=0.18u
Mp7 qb q VDD VDD pch W=1.0u L=0.18u
Mn7 qb q VSS VSS nch W=0.6u L=0.18u
Mn8 c ckb qb VSS nch W=0.6u L=0.18u
Mp8 c cki qb VDD pch W=1.6u L=0.18u
.ends DFFLATE
