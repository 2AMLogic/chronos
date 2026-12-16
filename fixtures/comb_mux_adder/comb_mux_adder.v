// comb_mux_adder: a 2:1 multiplexer feeding a half adder built from NAND gates.
//
//   a ---A\
//          MUX2 --m-- BUF --n --+
//   b ---B/          |          |
//   sel ----S--------+          |  n1 = NAND(n, ci)
//                              |  p  = NAND(n, n1)
//   ci ------------------------+  q  = NAND(ci, n1)
//                                 sum  = NAND(p, q) = n ^ ci
//                                 cout = NAND(n1, n1) = n & ci
//
// Arc senses exercised: MUX2 data arcs (A, B -> Z) and BUF are positive_unate,
// NAND2 arcs are negative_unate, and the MUX2 select arc (S -> Z) is
// non_unate, so sum and cout are reachable along paths of both polarities.
// Cells and arcs come from fixtures/chronos_test_stdcells.lib.
// Hand-derived arrivals, slews and slacks: README.md next to this file.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module comb_mux_adder (a, b, sel, ci, sum, cout);
  input  a, b, sel, ci;
  output sum, cout;

  wire m, n, n1, p, q;

  MUX2  umux ( .A(a),  .B(b),  .S(sel), .Z(m)   );
  BUF   ubuf ( .A(m),  .Z(n)                    );

  NAND2 un1  ( .A(n),  .B(ci), .ZN(n1)   );
  NAND2 up   ( .A(n),  .B(n1), .ZN(p)    );
  NAND2 uq   ( .A(ci), .B(n1), .ZN(q)    );
  NAND2 usum ( .A(p),  .B(q),  .ZN(sum)  );
  NAND2 uc   ( .A(n1), .B(n1), .ZN(cout) );
endmodule
