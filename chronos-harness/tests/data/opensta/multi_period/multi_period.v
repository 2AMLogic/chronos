// multi_period: registers between three clocks of periods in the ratios
// 1:2, 2:1 and 2:3, with an input delay and two output delays counted from
// virtual clocks of other periods.
//
//   d (vin, 70 ps) -> s1 (slow) -> i1 -> f1 (fast) -> out (vout, 70 ps)
//   d (vin, 70 ps) -> f2 (fast) -> s2 (slow) -> m1 (mid)   -> out2 (vout2, 50 ps)
//
// fast is 50 ps, slow 100 ps and mid 150 ps; slow and mid do not start at
// zero. Cells come from fixtures/chronos_test_stdcells.lib. The reports
// OpenSTA 3.1.0 printed for the design are next to this file, with the
// constraints in multi_period*.sdc.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module multi_period (fast, slow, mid, d, out, out2);
  input  fast, slow, mid, d;
  output out, out2;

  wire q1, q2, q3, n1;

  DFF s1 (.CK(slow), .D(d),  .Q(q1));
  INV i1 (.A(q1),    .ZN(n1));
  DFF f1 (.CK(fast), .D(n1), .Q(out));

  DFF f2 (.CK(fast), .D(d),  .Q(q3));
  DFF s2 (.CK(slow), .D(q3), .Q(q2));
  DFF m1 (.CK(mid),  .D(q2), .Q(out2));
endmodule
