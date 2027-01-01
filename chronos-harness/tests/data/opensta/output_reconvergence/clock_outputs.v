// clock_outputs: outputs that the clock network drives itself, beside one
// that a register on the same network launches.
//
//   clk -> b0 -> g (ga) -> b1 -> c -> ff, fk, fdiv
//                       -> b2 -> ckout           ga forwarded
//                       -> ugate -> gateout      ga gated by the data of ff
//   clk -> bm -> mout                            the master forwarded
//   fdiv/Q (gd) -> bd -> divout                  the half of ga forwarded
//   ff/Q -> uo -> dout                           launched by a register
//   g -> fk/D                                    the clock as register data
//
// Written for this repository. MIT licensed, like the rest of the repository.
module clock_outputs (clk, din, ckout, gateout, mout, divout, dout);
  input  clk, din;
  output ckout, gateout, mout, divout, dout;
  wire g, c, q, r, nd, d;

  BUF   b0 (.A(clk), .Z(g));
  BUF   b1 (.A(g), .Z(c));
  BUF   b2 (.A(g), .Z(ckout));
  BUF   bm (.A(clk), .Z(mout));
  NAND2 ugate (.A(g), .B(q), .ZN(gateout));

  DFF   fdiv (.CK(c), .D(nd), .Q(d));
  INV   udiv (.A(d), .ZN(nd));
  BUF   bd (.A(d), .Z(divout));

  DFF   ff (.CK(c), .D(din), .Q(q));
  DFF   fk (.CK(c), .D(g), .Q(r));
  BUF   uo (.A(q), .Z(dout));
endmodule
