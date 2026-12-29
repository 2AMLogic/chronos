// Two clocks and a divider inside a module, with registers in module
// instances. Written for this repository, MIT licensed.
module div2 (ck, gck);
  input ck;
  output gck;

  wire q, nq;

  DFF r ( .CK(ck), .D(nq), .Q(q) );
  INV i ( .A(q), .ZN(nq) );
  BUF out ( .A(q), .Z(gck) );
endmodule

module stage (ck, d, q);
  input ck;
  input [1:0] d;
  output [1:0] q;

  wire [1:0] n;

  DFF r0 ( .CK(ck), .D(d[0]), .Q(n[0]) );
  DFF r1 ( .CK(ck), .D(d[1]), .Q(n[1]) );
  INV u0 ( .A(n[0]), .ZN(q[0]) );
  BUF u1 ( .A(n[1]), .Z(q[1]) );
endmodule

module top (clka, clkb, din, dout);
  input clka, clkb;
  input [1:0] din;
  output [2:0] dout;

  wire gck;
  wire [1:0] s, t;

  div2 u_div ( .ck(clka), .gck(gck) );
  stage u_a ( .ck(clka), .d(din), .q(s) );
  stage u_b ( .ck(clkb), .d(s), .q(t) );
  stage u_g ( .ck(gck), .d({s[0], s[1]}), .q({dout[1], dout[0]}) );
  NAND2 u_mix ( .A(t[0]), .B(t[1]), .ZN(dout[2]) );
endmodule
