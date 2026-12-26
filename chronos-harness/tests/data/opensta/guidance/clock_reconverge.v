module clock_reconverge(input clk, input din, output dout);
  wire n;
  NAND2 u (.A(clk), .B(din), .ZN(n));
  BUF b (.A(n), .Z(dout));
endmodule
