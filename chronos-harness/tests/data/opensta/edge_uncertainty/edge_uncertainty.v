// edge_uncertainty: registers on both waveform edges of two clocks, for
// ../../../edge_uncertainty_sta.rs.
//
//   a -> ia -> an -> ra/CK    d -> ra/Q -> u --+          (falling edge of a)
//   a -------------> rp/CK    d -> rp/Q -------mx -> m    (rising edge of a)
//   b -> ib -> bn -> rc/CK    m -> rc/D                   (falling edge of b)
//   b -------------> ro/CK    m -> ro/D                   (rising edge of b)
//
// Every register clock pin but those behind an inverter sees the edge of the
// waveform; behind one, the pin rises where the waveform falls.
//
// Written for this repository. MIT licensed, like the rest of the repository.
module edge_uncertainty (a, b, d, sel, q, qo);
  input  a, b, d, sel;
  output q, qo;

  wire an, bn, qa, ua, qp, m;

  INV  ia (.A(a), .ZN(an));
  INV  ib (.A(b), .ZN(bn));
  DFF  ra (.CK(an), .D(d), .Q(qa));
  DFF  rp (.CK(a), .D(d), .Q(qp));
  BUF  u  (.A(qa), .Z(ua));
  MUX2 mx (.A(qp), .B(ua), .S(sel), .Z(m));
  DFF  rc (.CK(bn), .D(m), .Q(q));
  DFF  ro (.CK(b), .D(m), .Q(qo));
endmodule
