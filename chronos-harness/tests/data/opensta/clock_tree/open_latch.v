module top(input clk, input d, output q, output rq);
  wire lq, delayed, launched, rq_latch, rq_delayed;
  DLAT latch1 (.E(clk), .D(d), .Q(lq));
  BUF60 buf1 (.A(lq), .Z(delayed));
  DFF capture (.CK(clk), .D(delayed), .Q(q));

  DFF launch (.CK(clk), .D(d), .Q(launched));
  DLAT latch2 (.E(clk), .D(launched), .Q(rq_latch));
  BUF60 buf2 (.A(rq_latch), .Z(rq_delayed));
  DFF reg_capture (.CK(clk), .D(rq_delayed), .Q(rq));
endmodule
