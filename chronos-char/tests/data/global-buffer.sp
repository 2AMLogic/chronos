* Buffer with output junction capacitance to a resistive substrate.
* The global node would connect every instance placed in one circuit.
.global substrate
.subckt BUF a y vdd vss
Cin a vss 2.5f
Edrive drive vss a vss 1
Rout drive y 1k
Cj y substrate 10f
Rsub substrate vss 1k
.ends BUF
