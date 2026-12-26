// drive_limits: an inverter chain and a flop whose nets break the drive
// limits of their cells.
//
//   in1 --> u1 --> n1 --+--> u2 --> n2 --> ff1/D
//                      +--> u3 --> n3         ff1/Q --> out1
//
// Cells and limits come from drive_limits.lib beside this file. The SDC
// loads n1 far beyond what INV1/ZN may drive and slows the input so that
// the slews along the chain break max_transition; out1 breaks the library's
// default_max_capacitance. Written for this repository. MIT licensed.
module drive_limits (clk, in1, out1);
  input  clk, in1;
  output out1;

  wire n1, n2, n3;

  INV1 u1 ( .A(in1), .ZN(n1) );
  INV2 u2 ( .A(n1),  .ZN(n2) );
  INV2 u3 ( .A(n1),  .ZN(n3) );
  DFF1 ff1 ( .CK(clk), .D(n2), .Q(out1) );
endmodule
