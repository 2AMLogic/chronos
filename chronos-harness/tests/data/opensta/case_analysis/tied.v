// Written for this repository; MIT licensed. Cells from case_cells.lib.
module tied (a, b, c, w, x, y, z);
  input a, b, c;
  output w, x, y, z;
  wire t0, n;

  wire k;
  assign k = 1'b1;
  XOR2 g1 (.A(a), .B(1'b0), .Z(w));
  XORC g2 (.A(b), .B(k), .Z(x));
  TIE0 t (.Z(t0));
  MUX2 g3 (.A(a), .B(b), .S(t0), .Z(y));
  AND2 g4 (.A(c), .B(1'b0), .Z(n));
  MUX2 g5 (.A(n), .B(c), .S(b), .Z(z));
endmodule
