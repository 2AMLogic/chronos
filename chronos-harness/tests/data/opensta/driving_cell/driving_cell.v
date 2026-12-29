// driving_cell: four inputs, each through one cell to a register, for the
// driving cells of set_driving_cell.
//
//   a --> BUF u1 --> n1 --> ff1/D     a: driven by BUF, loaded by BUF/A alone
//   b --> BUF u2 --> n2 --> ff2/D     b: the same cell, behind 4 fF of wire
//   c --> INV u3 --> n3 --> ff3/D     c: driven by INV, which inverts
//   d --> BUF u4 --> n4 --> ff4/D     d: driven by NAND2X, which no
//                                     instance names
//   clk --> BUF ckbuf --> clk1 --> ff1..ff4/CK
//   ff1/Q --> dout
//
// Cells are from driving_cell.lib beside this file. Written for this
// repository. MIT licensed, like the rest of the repository.
module driving_cell (clk, a, b, c, d, dout);
  input  clk, a, b, c, d;
  output dout;

  wire n1, n2, n3, n4, clk1;

  BUF u1 ( .A(a),  .Z(n1) );
  BUF u2 ( .A(b),  .Z(n2) );
  INV u3 ( .A(c),  .ZN(n3) );
  BUF u4 ( .A(d),  .Z(n4) );

  BUF ckbuf ( .A(clk), .Z(clk1) );

  DFF ff1 ( .CK(clk1), .D(n1), .Q(dout) );
  DFF ff2 ( .CK(clk1), .D(n2), .Q() );
  DFF ff3 ( .CK(clk1), .D(n3), .Q() );
  DFF ff4 ( .CK(clk1), .D(n4), .Q() );
endmodule
