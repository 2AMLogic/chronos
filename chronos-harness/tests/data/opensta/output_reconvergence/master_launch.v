// master_launch: clock_modes with ffb clocked by the generated clock ga
// but launched by the primary clock m through ffp, so that the master of
// the capture reaches ckmux/Z through bufa on the rise and through invb
// on the fall. The two bounds of the insertion of ga then leave the master
// on different edges.
//
//   clk -> ckbuf -> clk1 -> bufa -> a --.
//                      -> invb -> b ----'+-> ckmux -> m (ga) -> ffa, ffb, ffc, ffdiv
//                      -> ffp -> ffq                   ffp -> ffb, ffq -> pout
//
// Written for this repository. MIT licensed, like the rest of the repository.
module master_launch (clk, sel, din, pout, bout, cout, gout);
  input  clk, sel, din;
  output pout, bout, cout, gout;
  wire clk1, a, b, m, nd, gd, qa, qb, qc, qd, pp, pq;

  BUF  ckbuf (.A(clk), .Z(clk1));
  BUF  bufa  (.A(clk1), .Z(a));
  INV  invb  (.A(clk1), .ZN(b));
  MUX2 ckmux (.A(a), .B(b), .S(sel), .Z(m));
  DFF  ffdiv (.CK(m), .D(nd), .Q(gd));
  INV  udiv  (.A(gd), .ZN(nd));

  DFF  ffa (.CK(m), .D(din), .Q(qa));
  DFF  ffb (.CK(m), .D(pp), .Q(qb));
  DFF  ffc (.CK(m), .D(qb), .Q(qc));
  DFF  ffd (.CK(gd), .D(qa), .Q(qd));
  DFF  ffp (.CK(clk1), .D(din), .Q(pp));
  DFF  ffq (.CK(clk1), .D(pp), .Q(pq));
  BUF  up (.A(pq), .Z(pout));
  BUF  ub (.A(qb), .Z(bout));
  BUF  uc (.A(qc), .Z(cout));
  BUF  ug (.A(qd), .Z(gout));
endmodule
