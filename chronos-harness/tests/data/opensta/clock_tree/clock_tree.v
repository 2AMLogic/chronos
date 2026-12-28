// clock_tree: registers on the branches of a propagated clock, for
// ../../../tests/clock_tree_sta.rs.
//
//   clk --> ckroot --> c0 -+-> ckA --> cA --> ff_a/CK
//                          +-> ckB --> cB --> ff_b/CK    ckB inverts: ff_b launches
//                          |                                 on the falling edge of clk
//                          +-> ckC --> cC --> ff_c/CK, ff_e/CK, ff_r/CK
//   clk2 --> ckD ------> cD ------> ff_d/CK
//
//   ff_a/Q --> ua --> ua2 --> ua3 -+
//                                  +-> um --> ff_c/D       din --> ff_a/D, ff_b/D, ff_r/D
//   ff_b/Q --> ub ----------------+
//
//   ff_d/Q --> ud --> ff_e/D                   ff_c/Q --> dout
//   ff_a/Q --> ur --> ff_r/RN
//
// ff_c captures data from two registers whose clock paths share a different
// part of the way with its own: ff_a is on a branch of the rising edge, and
// ff_b on the inverting branch, so its launch edge at the last common pin c0
// is the falling edge of clk. ff_e is captured from clk but launched from
// clk2, a clock its capture path shares nothing with, and the reset of ff_r
// is released by ff_a, so its recovery and removal checks are launched by a
// register. Cells come from fixtures/chronos_test_stdcells.lib; the arrivals,
// credits and slacks are derived by hand in README.md next to this file.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module clock_tree (clk, clk2, din, dout);
  input  clk, clk2, din;
  output dout;

  wire c0, cA, cB, cC, cD, qa, na, na2, na3, db, db1, dc, nr, qd, nd;

  BUF  ckroot ( .A(clk),  .Z(c0) );
  BUF  ckA    ( .A(c0),   .Z(cA) );
  INV  ckB    ( .A(c0),   .ZN(cB) );
  BUF  ckC    ( .A(c0),   .Z(cC) );
  BUF  ckD    ( .A(clk2), .Z(cD) );

  DFF  ff_a   ( .CK(cA),  .D(din), .Q(qa) );
  DFF  ff_b   ( .CK(cB),  .D(din), .Q(db) );
  DFF  ff_d   ( .CK(cD),  .D(din), .Q(qd) );

  INV  ua     ( .A(qa),   .ZN(na) );
  BUF  ua2    ( .A(na),   .Z(na2) );
  BUF  ua3    ( .A(na2),  .Z(na3) );
  BUF  ub     ( .A(db),   .Z(db1) );
  NAND2 um    ( .A(na3),  .B(db1), .ZN(dc) );

  DFF  ff_c   ( .CK(cC),  .D(dc),  .Q(dout) );

  BUF  ud     ( .A(qd),   .Z(nd) );
  DFF  ff_e   ( .CK(cC),  .D(nd),  .Q() );

  INV  ur     ( .A(qa),   .ZN(nr) );
  DFFRN ff_r  ( .CK(cC),  .D(din), .RN(nr), .Q() );
endmodule
