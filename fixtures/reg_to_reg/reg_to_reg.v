// reg_to_reg: a two-flop pipeline with a buffered clock tree.
//
//   clk -> ckbuf1 -> clk1 -> ff1/CK        din -> ff1/D
//   clk -> ckbuf2 -> clk2 -> ff2/CK
//   ff1/Q -> u1 -> ubuf -> ff2/D           ff2/Q -> dout
//
// The two clock buffers drive different loads, so ff2 captures a little after
// ff1 launches. Cells and arcs come from fixtures/chronos_test_stdcells.lib;
// wire capacitances are explicit `set_load` lines in reg_to_reg.sdc.
// Hand-derived arrivals, slews and slacks: README.md next to this file.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module reg_to_reg (clk, din, dout);
  input  clk, din;
  output dout;

  wire clk1, clk2, q1, n1, n2;

  BUF ckbuf1 ( .A(clk),  .Z(clk1) );
  BUF ckbuf2 ( .A(clk),  .Z(clk2) );

  DFF ff1 ( .CK(clk1), .D(din), .Q(q1) );

  INV u1    ( .A(q1),   .ZN(n1) );
  BUF ubuf  ( .A(n1),   .Z(n2)  );

  DFF ff2 ( .CK(clk2), .D(n2),  .Q(dout) );
endmodule
