* Flip-flops with an asynchronous reset for flops_reset.lib: the
* transmission-gate master-slave D flip-flops of flops.sp with a reset
* acting on the master input node a and the slave input node c, where
* q = !c. Terminals in skeleton order, then VDD and VSS.
*
* DFFRN captures on the rising edge of CK and clears while RN is low. The
* inverter rnb follows RN: its high end pulls a down, and RN itself pulls c
* up. The reset reaches the master one inverter delay after RN moves, so
* releasing RN just before CK leaves the master still cleared at the edge:
* a positive recovery time and a negative removal time.
.subckt DFFRN CK D RN Q VDD VSS
Mpck ckb ck VDD VDD pch W=3.2u L=0.18u
Mnck ckb ck VSS VSS nch W=2.0u L=0.18u
Mprn rnb rn VDD VDD pch W=2.6u L=0.18u
Mnrn rnb rn VSS VSS nch W=1.6u L=0.18u
Mn1 a ckb d VSS nch W=2.4u L=0.18u
Mp1 a ck d VDD pch W=2.6u L=0.18u
Mnr a rnb VSS VSS nch W=6.0u L=0.18u
Mp2 b a VDD VDD pch W=2.6u L=0.18u
Mn2 b a VSS VSS nch W=1.6u L=0.18u
Mp3 fb b VDD VDD pch W=1.0u L=0.18u
Mn3 fb b VSS VSS nch W=0.6u L=0.18u
Mn4 a ck fb VSS nch W=0.6u L=0.18u
Mp4 a ckb fb VDD pch W=1.0u L=0.18u
Mn5 c ck b VSS nch W=2.4u L=0.18u
Mp5 c ckb b VDD pch W=2.6u L=0.18u
Mpr c rn VDD VDD pch W=4.0u L=0.18u
Mp6 q c VDD VDD pch W=2.6u L=0.18u
Mn6 q c VSS VSS nch W=1.6u L=0.18u
Mp7 qb q VDD VDD pch W=1.0u L=0.18u
Mn7 qb q VSS VSS nch W=0.6u L=0.18u
Mn8 c ckb qb VSS nch W=0.6u L=0.18u
Mp8 c ck qb VDD pch W=1.6u L=0.18u
.ends DFFRN

* DFFNP captures on the falling edge of CK, with the clock connections of
* the transmission gates swapped as in DFFN, and presets while P is high. P
* pulls the master output b and the slave input c down without an inverter.
* The master keeps sampling D while the reset holds; it is only the feedback
* through b that clears it after the edge, which takes the weak feedback
* gates some time. Releasing P after the edge therefore lets a D sampled
* during the reset reach the output: a positive removal time, and a recovery
* time set by the rise of b.
.subckt DFFNP D CK P Q QN VDD VSS
Mpck ckb ck VDD VDD pch W=3.2u L=0.18u
Mnck ckb ck VSS VSS nch W=2.0u L=0.18u
Mn1 a ck d VSS nch W=2.4u L=0.18u
Mp1 a ckb d VDD pch W=2.6u L=0.18u
Mp2 b a VDD VDD pch W=2.6u L=0.18u
Mn2 b a VSS VSS nch W=1.6u L=0.18u
Mnb b p VSS VSS nch W=8.0u L=0.18u
Mp3 fb b VDD VDD pch W=1.0u L=0.18u
Mn3 fb b VSS VSS nch W=0.6u L=0.18u
Mn4 a ckb fb VSS nch W=0.6u L=0.18u
Mp4 a ck fb VDD pch W=1.0u L=0.18u
Mn5 c ckb b VSS nch W=2.4u L=0.18u
Mp5 c ck b VDD pch W=2.6u L=0.18u
Mnr c p VSS VSS nch W=4.0u L=0.18u
Mp6 q c VDD VDD pch W=2.6u L=0.18u
Mn6 q c VSS VSS nch W=1.6u L=0.18u
Mp7 QN q VDD VDD pch W=1.0u L=0.18u
Mn7 QN q VSS VSS nch W=0.6u L=0.18u
Mn8 c ck QN VSS nch W=0.6u L=0.18u
Mp8 c ckb QN VDD pch W=1.6u L=0.18u
.ends DFFNP
