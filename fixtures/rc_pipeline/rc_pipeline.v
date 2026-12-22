// rc_pipeline: a two-flop pipeline whose clock and data nets carry extracted
// RC trees.
//
//   clk -> ckbuf -> ck -+-> ff1/CK         din -> ff1/D
//                       +-> ff2/CK
//   ff1/Q -> tap -+-> u1 -> n1 -> ff2/D    ff2/Q -> dout
//                 +-> tap (output port)
//
// The nets ck, tap and n1 are annotated in rc_pipeline.spef: ck and tap
// branch, and one coupling capacitor ties tap to n1. The nets clk, din and
// dout have no SPEF block; dout keeps the `set_load` wire load of
// rc_pipeline.sdc. Cells and arcs come from fixtures/chronos_test_stdcells.lib.
// Hand-derived loads, wire delays, arrivals and slacks: README.md next to
// this file.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module rc_pipeline (clk, din, dout, tap);
  input  clk, din;
  output dout, tap;

  wire ck, n1;

  BUF ckbuf ( .A(clk), .Z(ck) );

  DFF ff1 ( .CK(ck), .D(din), .Q(tap) );

  INV u1  ( .A(tap), .ZN(n1) );

  DFF ff2 ( .CK(ck), .D(n1),  .Q(dout) );
endmodule
