// Combinational paths from a and b, one gate where they reconverge, and a two-flop pipeline whose
// capturing flop is clocked through a buffer. Written for this repository;
// MIT licensed. Cells from fixtures/chronos_test_stdcells.lib.
module two_path (clk, d, a, b, y, z, q, w);
  input  clk, d, a, b;
  output y, z, q, w;

  wire n1, q1, clk2;

  NAND2 u1 ( .A(a),  .B(b), .ZN(n1) );
  BUF   u2 ( .A(n1), .Z(y)  );
  INV   u3 ( .A(a),  .ZN(z) );
  NAND2 u4 ( .A(n1), .B(b), .ZN(w) );

  BUF   ckbuf ( .A(clk), .Z(clk2) );
  DFF   ff1 ( .CK(clk),  .D(d),  .Q(q1) );
  DFF   ff2 ( .CK(clk2), .D(q1), .Q(q)  );
endmodule
