// async_reset: a D flip-flop with an asynchronous reset behind two buffers.
//
//   clk -> ckbuf -> clk1 -> ff1/CK
//   rn  -> rnbuf -> rn1  -> ff1/RN        din -> ff1/D
//                                        ff1/Q -> dout
//
// The reset rn arrives from outside the block, through a buffer of its own,
// at the reset pin of ff1. Its rising edge ends the reset and has to come
// early enough before the clock edge (recovery); its falling edge begins the
// reset and has to stay away from the clock edge (removal). The clock is
// buffered, so the checks are made against the clock edge as it reaches the
// flop. Cells and arcs come from fixtures/chronos_test_stdcells.lib; wire
// capacitances are explicit `set_load` lines in async_reset.sdc.
// Hand-derived arrivals, slews and slacks: README.md next to this file.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module async_reset (clk, rn, din, dout);
  input  clk, rn, din;
  output dout;

  wire clk1, rn1;

  BUF  ckbuf ( .A(clk), .Z(clk1) );
  BUF  rnbuf ( .A(rn),  .Z(rn1)  );

  DFFRN ff1 ( .CK(clk1), .D(din), .RN(rn1), .Q(dout) );
endmodule
