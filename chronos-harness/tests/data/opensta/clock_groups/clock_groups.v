// clock_groups: registers in three clock domains, for
// ../../../tests/clock_groups_sta.rs.
//
//   d --> ra/Q --------+
//                      mx --> rc/Q --> q      ra: a   rb: b   rc: c   ro: a
//   d --> rb/Q --> u --+                      d --> ro/Q --> qo       a --> cko
//
// Written for this repository. MIT licensed, like the rest of the repository.
module clock_groups (a, b, c, d, sel, q, qo, cko);
  input  a, b, c, d, sel;
  output q, qo, cko;

  wire qa, qb, bb, m;

  DFF  ra (.CK(a), .D(d), .Q(qa));
  DFF  rb (.CK(b), .D(d), .Q(qb));
  BUF  u  (.A(qb), .Z(bb));
  MUX2 mx (.A(qa), .B(bb), .S(sel), .Z(m));
  DFF  rc (.CK(c), .D(m), .Q(q));
  DFF  ro (.CK(a), .D(d), .Q(qo));
  assign cko = a;
endmodule
