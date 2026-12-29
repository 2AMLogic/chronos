// Written for this repository; MIT licensed. Cells from case_cells.lib.
module mux (clk, a, b, s, q, y);
  input clk, a, b, s;
  output q, y;
  wire qa, qb, nb, m;

  DFF ffa (.CK(clk), .D(a), .Q(qa));
  DFF ffb (.CK(clk), .D(b), .Q(qb));
  INV inv (.A(qb), .ZN(nb));
  MUX2 mux (.A(qa), .B(nb), .S(s), .Z(m));
  DFF ff (.CK(clk), .D(m), .Q(q));
  BUF out (.A(m), .Z(y));
endmodule
