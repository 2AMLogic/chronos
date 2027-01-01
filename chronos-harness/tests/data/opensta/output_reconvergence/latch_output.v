// The same opening launches both outputs. Only the second data input
// arrives after the late opening and controls its output's setup path.
module latch_output (c, din, late, y, z);
  input c, din, late;
  output y, z;
  wire g;

  BUF45 b0 (.A(c), .Z(g));
  DLAT latch1 (.E(g), .D(din), .Q(y));
  DLAT latch2 (.E(g), .D(late), .Q(z));
endmodule
