// Flip-flops and latches on the clock port, behind a buffer and behind the
// buffer and an inverter.
module clock_limits (clk, d, q);
  input clk, d;
  output q;
  wire b, n;
  CKBUF buf0 (.A(clk), .Z(b));
  CKINV inv0 (.A(b), .Z(n));
  FFA fa_p (.CK(clk), .D(d), .Q(q));
  FFT ft_p (.CK(clk), .D(d));
  LAT la_p (.G(clk), .D(d));
  FFA fa_b (.CK(b), .D(d));
  FFT ft_b (.CK(b), .D(d));
  LAT la_b (.G(b), .D(d));
  FFA fa_n (.CK(n), .D(d));
  FFT ft_n (.CK(n), .D(d));
  LAT la_n (.G(n), .D(d));
endmodule
