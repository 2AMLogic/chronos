module buffered_clock_reconverge(input clk, input din, output dout);
  wire ck1, n;
  BUF c (.A(clk), .Z(ck1));
  NAND2 u (.A(ck1), .B(din), .ZN(n));
  BUF b (.A(n), .Z(dout));
endmodule
