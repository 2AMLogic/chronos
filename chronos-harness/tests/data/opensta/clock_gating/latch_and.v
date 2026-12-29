// latch_and: the discrete form of a latch-based clock gate, a latch that is
// open while the clock is low feeding an AND of the clock. The design of
// ../../../clock_gating_sta.rs.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module latch_and (clk, en, d, q);
  input  clk, en, d;
  output q;

  wire cb, eq, le, gclk;

  BUF   cbuf ( .A(clk), .Z(cb) );
  DFF   f_en ( .CK(cb), .D(en), .Q(eq) );
  DLATN lat  ( .GN(cb), .D(eq), .Q(le) );
  AND2  g    ( .A(cb), .B(le), .Z(gclk) );
  DFF   f    ( .CK(gclk), .D(d), .Q(q) );
endmodule
