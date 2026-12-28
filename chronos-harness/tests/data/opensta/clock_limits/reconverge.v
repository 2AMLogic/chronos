// A flip-flop clocked through the OR of a one-buffer and a two-buffer branch.
module reconverge (clk, d, q);
  input clk, d;
  output q;
  wire a, b, c, m;
  CKBUF buf0 (.A(clk), .Z(a));
  CKBUF buf1 (.A(a), .Z(b));
  CKBUF buf2 (.A(a), .Z(c));
  CKBUF buf3 (.A(c), .Z(m));
  wire ck;
  CKOR or0 (.A(b), .B(m), .Z(ck));
  FF ff0 (.CK(ck), .D(d), .Q(q));
endmodule
