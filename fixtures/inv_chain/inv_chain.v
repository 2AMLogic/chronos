// inv_chain: a 4-stage inverter chain, the smallest end-to-end timing fixture.
//
//   in1 -> u1 -> n1 -> u2 -> n2 -> u3 -> n3 -> u4 -> out1
//
// The wire capacitance of each net is an explicit `set_load -wire_load` in
// inv_chain.sdc; the cells and arcs come from fixtures/chronos_test_stdcells.lib.
// Hand-derived arrivals, slews and slacks: README.md next to this file.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module inv_chain (in1, out1);
  input  in1;
  output out1;

  wire n1, n2, n3;

  INV u1 ( .A(in1),  .ZN(n1)   );
  INV u2 ( .A(n1),   .ZN(n2)   );
  INV u3 ( .A(n2),   .ZN(n3)   );
  INV u4 ( .A(n3),   .ZN(out1) );
endmodule
