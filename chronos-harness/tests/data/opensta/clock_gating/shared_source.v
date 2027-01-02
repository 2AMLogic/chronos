// shared_source: an AND clock gate whose enable and clock count from one
// generated clock. The design of ../../../clock_gating_sta.rs.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module shared_source (clk, en, d, q);
  input  clk, en, d;
  output q;

  wire cb, gclk;

  BUF  cbuf ( .A(clk), .Z(cb) );
  AND2 gate ( .A(cb), .B(en), .Z(gclk) );
  DFF  cap  ( .CK(gclk), .D(d), .Q(q) );
endmodule
