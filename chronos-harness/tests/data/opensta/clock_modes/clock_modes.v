// clock_modes: one input carries two clocks, and the output of a mux on its
// network carries two generated clocks of them. A divider halves one of
// them into a third.
//
//   clk -> ckbuf -> clk1 -> bufa -> a --.
//                      -> invb -> b ----'+-> ckmux -> m (ga, gb) -> ffa, ffb, ffc, ffdiv
//                      -> ffp -> ffq                            ffdiv/Q (gd) -> ffd
//
//   ffa -> ffb -> ffc: between the generated modes, and within each
//   ffa -> ffd: from a mode into its half
//   ffp -> ffq: between the primary modes, and within each
//
// Written for this repository. MIT licensed, like the rest of the repository.
module clock_modes (clk, sel, din, pout, bout, cout, gout);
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
  DFF  ffb (.CK(m), .D(qa), .Q(qb));
  DFF  ffc (.CK(m), .D(qb), .Q(qc));
  DFF  ffd (.CK(gd), .D(qa), .Q(qd));
  DFF  ffp (.CK(clk1), .D(din), .Q(pp));
  DFF  ffq (.CK(clk1), .D(pp), .Q(pq));
  BUF  up (.A(pq), .Z(pout));
  BUF  ub (.A(qb), .Z(bout));
  BUF  uc (.A(qc), .Z(cout));
  BUF  ug (.A(qd), .Z(gout));
endmodule
