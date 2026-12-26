* Buffer with output junction capacitance to a resistive substrate.
* The global node would connect every instance placed in one circuit.
* Exercise a case-insensitive collision with the first testbench prefix.
.global ChRoNoS_In
.subckt BUF a y z vdd vss
Cin a vss 2.5f
Edrive drive vss a vss 1
Rout drive y 1k
Rspare drive z 1k
Cj y ChRoNoS_In 10f
Rsub ChRoNoS_In vss 1k
.ends BUF
