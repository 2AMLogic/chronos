module driven_clock(input clk, input gclock, input d, output q);
  DFF capture (.CK(gclock), .D(d), .Q(q));
endmodule
