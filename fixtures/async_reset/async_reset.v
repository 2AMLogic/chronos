// async_reset: a D flip-flop with an asynchronous reset behind buffers, its
// output feeding a second flip-flop.
//
//   clk -> ckbuf  -> clk1 -> ff1/CK
//   rn  -> rnbuf  -> rn1  -> ff1/RN        din -> ff1/D
//                                         ff1/Q -> dq -> ff2/D
//   clk -> ckbuf2 -> clk2 -> ff2/CK        ff2/Q -> dout
//
// The reset rn arrives from outside the block, through a buffer of its own,
// at the reset pin of ff1. Its rising edge ends the reset and has to come
// early enough before the clock edge (recovery); its falling edge begins the
// reset and has to stay away from the clock edge (removal). The falling edge
// also clears Q of ff1, through the clear arc of the cell, and what it
// launches crosses dq to the data pin of ff2, where it is both the latest
// and the earliest arrival. Each flip-flop has a clock buffer of its own, so
// the two see the same clock edge. Cells and arcs come from
// fixtures/chronos_test_stdcells.lib; wire capacitances are explicit
// `set_load` lines in async_reset.sdc. Hand-derived arrivals, slews and
// slacks: README.md next to this file.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module async_reset (clk, rn, din, dout);
  input  clk, rn, din;
  output dout;

  wire clk1, clk2, rn1, dq;

  BUF   ckbuf  ( .A(clk), .Z(clk1) );
  BUF   ckbuf2 ( .A(clk), .Z(clk2) );
  BUF   rnbuf  ( .A(rn),  .Z(rn1)  );

  DFFRN ff1 ( .CK(clk1), .D(din), .RN(rn1), .Q(dq) );
  DFF   ff2 ( .CK(clk2), .D(dq),  .Q(dout) );
endmodule
