// gates: an AND and an OR clock gate, each clocking a flip-flop, with two
// gates that are not checked: one whose output is data alone and one whose
// enable is tied high. The design of ../../../clock_gating_sta.rs.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module gates (clk, en_and, en_or, d, q_and, q_or, q_tied, data);
  input  clk, en_and, en_or, d;
  output q_and, q_or, q_tied, data;

  wire cb, gand, gor, gtied;

  BUF  cbuf   ( .A(clk), .Z(cb) );
  AND2 g_and  ( .A(cb), .B(en_and), .Z(gand) );
  OR2  g_or   ( .A(cb), .B(en_or),  .Z(gor) );
  AND2 g_data ( .A(cb), .B(en_and), .Z(data) );
  AND2 g_tied ( .A(cb), .B(1'b1),   .Z(gtied) );
  DFF  f_and  ( .CK(gand),  .D(d), .Q(q_and) );
  DFF  f_or   ( .CK(gor),   .D(d), .Q(q_or) );
  DFF  f_tied ( .CK(gtied), .D(d), .Q(q_tied) );
endmodule
