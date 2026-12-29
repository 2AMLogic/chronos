* Default BSIM4 parameters, chosen because the transient that stands in for
* an operating point drifts from it at the default tolerance.
.model nleak nmos level=54
.model pleak pmos level=54
.subckt INV a y vdd vss
mp y a vdd vdd pleak w=1u l=0.15u
mn y a vss vss nleak w=0.65u l=0.15u
.ends
