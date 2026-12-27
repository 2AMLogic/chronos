// clear_preset: a flip-flop with an asynchronous reset whose output feeds a
// flip-flop with an asynchronous set, for the harness's own comparison of
// the clear and the preset arc with the oracle.
//
//   clk -> ckbuf -> clk1 -> ff1/CK, ff2/CK
//   rn  -> rnbuf -> rn1  -> ff1/RN        din -> ff1/D
//   sn  -> snbuf -> sn1  -> ff2/SN        ff1/Q -> q1 -> ff2/D
//                                        ff2/Q -> q2
//
// The falling edge of rn clears Q of ff1 through the clear arc of the cell,
// to the port q1 and on to the data pin of ff2; the rising edge of sn sets Q
// of ff2 through its preset arc, to the port q2. Cells and arcs come from
// clear_preset.lib next to this file; the constraints are in
// clear_preset.sdc and the hand-derived numbers in README.md.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module clear_preset (clk, rn, sn, din, q1, q2);
  input  clk, rn, sn, din;
  output q1, q2;

  wire clk1, rn1, sn1;

  BUF   ckbuf ( .A(clk), .Z(clk1) );
  BUF   rnbuf ( .A(rn),  .Z(rn1)  );
  BUF   snbuf ( .A(sn),  .Z(sn1)  );

  DFFRN ff1 ( .CK(clk1), .D(din), .RN(rn1), .Q(q1) );
  DFFSN ff2 ( .CK(clk1), .D(q1),  .SN(sn1), .Q(q2) );
endmodule
