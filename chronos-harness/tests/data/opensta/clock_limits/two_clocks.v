// A flip-flop on each of two clocks and one on the OR of the two.
module two_clocks (clk, clk2, d, q);
  input clk, clk2, d;
  output q;
  wire ck;
  CKOR or0 (.A(clk), .B(clk2), .Z(ck));
  FF ff_a (.CK(clk), .D(d), .Q(q));
  FF ff_b (.CK(clk2), .D(d));
  FF ff_or (.CK(ck), .D(d));
endmodule
