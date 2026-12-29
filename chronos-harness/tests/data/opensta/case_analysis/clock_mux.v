// Written for this repository; MIT licensed. Cells from case_cells.lib.
module clock_mux (fast, slow, s, d, q);
  input fast, slow, s, d;
  output q;
  wire sb, ck, n;

  BUF slowbuf (.A(slow), .Z(sb));
  MUX2 mux (.A(fast), .B(sb), .S(s), .Z(ck));
  DFF ff1 (.CK(ck), .D(d), .Q(n));
  DFF ff2 (.CK(ck), .D(n), .Q(q));
endmodule
