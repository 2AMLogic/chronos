// Two cross-coupled NAND gates: a combinational loop until one arc of it is
// disabled. Written for this repository; MIT licensed. Cells from
// fixtures/chronos_test_stdcells.lib.
module feedback (a, b, y);
  input  a, b;
  output y;

  wire n1, n2;

  NAND2 u1 ( .A(a),  .B(n2), .ZN(n1) );
  NAND2 u2 ( .A(n1), .B(b),  .ZN(n2) );
  BUF   u3 ( .A(n2), .Z(y)  );
endmodule
