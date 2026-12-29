// Written for this repository; MIT licensed. Cells from case_cells.lib.
module scan (clk, d, si, se, rn, en, q, r, l);
  input clk, d, si, se, rn, en;
  output q, r, l;
  wire n1, m1, n2, n3;

  SDFF f1 (.CK(clk), .D(d), .SI(si), .SE(se), .Q(n1));
  BUF b1 (.A(n1), .Z(m1));
  DFFRN f2 (.CK(clk), .D(m1), .RN(rn), .Q(n2));
  SDFF f3 (.CK(clk), .D(n2), .SI(n1), .SE(se), .Q(q));
  DFFRN f4 (.CK(clk), .D(n2), .RN(rn), .Q(r));
  LAT lat (.D(n2), .E(en), .Q(n3));
  BUF b2 (.A(n3), .Z(l));
endmodule
