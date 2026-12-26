module independent_bound(input clk, input din, output monitor, output dout);
  wire trunk;
  INV1 u1 (.A(clk), .ZN(trunk));
  INV2 u2 (.A(trunk), .ZN(monitor));
  BUF1 d (.A(din), .Z(dout));
endmodule
