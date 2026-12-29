* A flip-flop with both a clear and a preset for flops_both.lib: DFFRN of
* flops_reset.sp, which clears its master input node a and its slave input
* node c while RN is low, with the preset transistors of DFFNP, which pull
* the master output b and the slave input c low while P is high, so that
* q = !c rises. QN is q through an inverter. Terminals in skeleton order,
* then VDD and VSS.
*
* While both pins assert, each reset acts on the slave input node c: the
* clear's pull-up and the preset's pull-down of the same width oppose each
* other, and the nmos pull-down, with the larger transconductance of the
* level-1 model, holds c near ground. The preset dominates: IQ stays high
* and IQN low, as the skeleton states.
.subckt DFFRP CK D RN P Q QN VDD VSS
Mpck ckb ck VDD VDD pch W=3.2u L=0.18u
Mnck ckb ck VSS VSS nch W=2.0u L=0.18u
Mprn rnb rn VDD VDD pch W=2.6u L=0.18u
Mnrn rnb rn VSS VSS nch W=1.6u L=0.18u
Mn1 a ckb d VSS nch W=2.4u L=0.18u
Mp1 a ck d VDD pch W=2.6u L=0.18u
Mnr a rnb VSS VSS nch W=6.0u L=0.18u
Mp2 b a VDD VDD pch W=2.6u L=0.18u
Mn2 b a VSS VSS nch W=1.6u L=0.18u
Mnb b p VSS VSS nch W=8.0u L=0.18u
Mp3 fb b VDD VDD pch W=1.0u L=0.18u
Mn3 fb b VSS VSS nch W=0.6u L=0.18u
Mn4 a ck fb VSS nch W=0.6u L=0.18u
Mp4 a ckb fb VDD pch W=1.0u L=0.18u
Mn5 c ck b VSS nch W=2.4u L=0.18u
Mp5 c ckb b VDD pch W=2.6u L=0.18u
Mpr c rn VDD VDD pch W=4.0u L=0.18u
Mnp c p VSS VSS nch W=4.0u L=0.18u
Mp6 q c VDD VDD pch W=2.6u L=0.18u
Mn6 q c VSS VSS nch W=1.6u L=0.18u
Mp7 qb q VDD VDD pch W=1.0u L=0.18u
Mn7 qb q VSS VSS nch W=0.6u L=0.18u
Mn8 c ckb qb VSS nch W=0.6u L=0.18u
Mp8 c ck qb VDD pch W=1.6u L=0.18u
Mp9 QN q VDD VDD pch W=2.6u L=0.18u
Mn9 QN q VSS VSS nch W=1.6u L=0.18u
.ends DFFRP
