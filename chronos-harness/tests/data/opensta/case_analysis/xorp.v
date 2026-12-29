// Written for this repository; MIT licensed. Cells from case_cells.lib.
module xorp (a, b, c, d, x, y, z);
  input a, b, c, d;
  output x, y, z;
  wire n;

  XOR2 g1 (.A(a), .B(b), .Z(n));
  BUF g2 (.A(n), .Z(x));
  XORC g3 (.A(c), .B(b), .Z(y));
  XORU g4 (.A(d), .B(b), .Z(z));
endmodule
