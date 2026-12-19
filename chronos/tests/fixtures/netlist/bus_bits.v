/* bus_bits: a synthetic netlist for the structural Verilog reader, written
 * for this repository. MIT licensed, like the rest of the repository.
 *
 * Buses are declared in both directions and selected bit by bit, a net has
 * an escaped identifier with a character no simple identifier may hold, and
 * the second module declares its ports in the port list instead of the
 * module body. Nothing here models real silicon.
 */
`timescale 1ps/1ps
module bus_bits (d, s, y, z);
  input  [3:0] d;
  input  [0:3] s;
  output y;
  output [1:0] z;

  wire   [3:0] w;
  wire   \odd+net ;

  INV u1 ( .A(d[2]),  .ZN(w[0]) );
  INV u2 ( .A(w[0]),  .ZN(\odd+net ) );
  INV u3 ( .A(\odd+net ), .ZN(y) );
  BUF b0 ( .A(s[1]),  .Z(z[0]) );
  BUF b1 ( .A(d[0]),  .Z(z[1]) );
endmodule

module ansi_ports (input a, input wire b, output [1:0] q);
  NAND2 n0 ( .A(a), .B(b), .ZN(q[0]) );
  NAND2 n1 ( .A(b), .B(a), .ZN(q[1]) );
endmodule
