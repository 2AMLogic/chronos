// icg: a library-defined latch-based integrated clock gate. The design of
// ../../../clock_gating_sta.rs.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module icg (clk, en, d, q);
  input  clk, en, d;
  output q;

  wire cb, gclk;

  BUF cbuf ( .A(clk), .Z(cb) );
  ICG g    ( .CK(cb), .EN(en), .GCLK(gclk) );
  DFF f    ( .CK(gclk), .D(d), .Q(q) );
endmodule
