module io_delays(input ca, input cb, input in1, output out1);
  BUF u_data (.A(in1), .Z(out1));
endmodule
