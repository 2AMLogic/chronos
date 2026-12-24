// false_reconverge: a register path and an input path reconverge on one pin.
//
//   clk --> ckbuf --> c1 --> ff1/CK        din --> ff1/D
//                            ff2/CK        ff2/Q --> dout
//
//   ff1/Q ---------A\
//                    NAND2 -- n3 --+--> ff2/D
//   in2 --> un1 ---B/              +--> ubuf --> out1
//
// The net n3 is driven by un2/ZN and loads ff2/D and ubuf/A, so every path
// through it ends at the shared pin un2/ZN (the check at ff2/D) and goes on
// to out1. The branch through un1 arrives last there, and a set_false_path
// in false_reconverge.sdc removes it: the register path behind it is then
// the one reported. Cells and arcs come from
// fixtures/chronos_test_stdcells.lib. Hand-derived arrivals, slews and
// slacks: README.md next to this file.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module false_reconverge (clk, din, in2, dout, out1);
  input  clk, din, in2;
  output dout, out1;

  wire c1, q1, n2, n3;

  BUF  ckbuf ( .A(clk), .Z(c1) );

  DFF  ff1 ( .CK(c1), .D(din), .Q(q1) );
  INV  un1 ( .A(in2), .ZN(n2) );

  NAND2 un2 ( .A(q1), .B(n2), .ZN(n3) );

  BUF  ubuf ( .A(n3),  .Z(out1) );
  DFF  ff2  ( .CK(c1), .D(n3),  .Q(dout) );
endmodule
