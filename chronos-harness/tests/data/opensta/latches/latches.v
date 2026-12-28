// latches: a two-phase chain of three transparent latches with a gate
// between each pair, the design of ../../../tests/latches_sta.rs.
//
//   d --> l1/Q --> g1 --> l2/D         l2/Q --> g2 --> l3/Q --> z
//   ck1 --> l1/E, l3/E                 ck2 --> l2/E
//
// d arrives 1 ps after the rising edge of p1. p1 rises at 0 ps and falls at
// 40 ps of a 100 ps period, p2 at 50 and 90:
// each latch is open for 40 ps. Cells come from latches.lib next to this
// file; the arrivals, borrows and slacks are derived by hand in README.md.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module latches (ck1, ck2, d, z);
  input  ck1, ck2, d;
  output z;

  wire q1, n1, q2, n2;

  DLAT  l1 ( .E(ck1), .D(d),  .Q(q1) );
  BUF60 g1 ( .A(q1),  .Z(n1) );
  DLAT  l2 ( .E(ck2), .D(n1), .Q(q2) );
  BUF45 g2 ( .A(q2),  .Z(n2) );
  DLAT  l3 ( .E(ck1), .D(n2), .Q(z) );
endmodule
