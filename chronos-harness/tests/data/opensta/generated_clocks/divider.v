// divider: a divide-by-two flip-flop and a clock inverter beside the clock
// they derive from.
//
//   clk -> ckbuf -> clk1 -> ffdiv/CK       ffdiv/Q -> udiv -> ffdiv/D
//   ffdiv/Q (generated clock) -> gbuf -> ffg1/CK, ffg2/CK
//   clk1 -> ckinv (generated, inverted) -> ffi1/CK
//
//   master to divided:   ffm1 -> u1 -> ffg1
//   within divided:      ffg1 -> u2 -> ffg2
//   divided to master:   ffg2 -> u3 -> ffm2
//   master to inverted:  ffm1 -> ffi1
//   inverted to master:  ffi1 -> u4 -> ffi2
//
// Written for this repository. MIT licensed, like the rest of the repository.
module divider (clk, din, dout, iout);
  input  clk, din;
  output dout, iout;
  wire clk1, div, dn, gclk, qm, n1, q1, n2, q2, n3, nclk, qi, ni;

  BUF ckbuf ( .A(clk), .Z(clk1) );
  DFF ffdiv ( .CK(clk1), .D(dn), .Q(div) );
  INV udiv  ( .A(div), .ZN(dn) );
  BUF gbuf  ( .A(div), .Z(gclk) );

  DFF ffm1 ( .CK(clk1), .D(din), .Q(qm) );
  BUF u1   ( .A(qm), .Z(n1) );
  DFF ffg1 ( .CK(gclk), .D(n1), .Q(q1) );
  INV u2   ( .A(q1), .ZN(n2) );
  DFF ffg2 ( .CK(gclk), .D(n2), .Q(q2) );
  BUF u3   ( .A(q2), .Z(n3) );
  DFF ffm2 ( .CK(clk1), .D(n3), .Q(dout) );

  INV ckinv ( .A(clk1), .ZN(nclk) );
  DFF ffi1  ( .CK(nclk), .D(qm), .Q(qi) );
  BUF u4    ( .A(qi), .Z(ni) );
  DFF ffi2  ( .CK(clk1), .D(ni), .Q(iout) );
endmodule
