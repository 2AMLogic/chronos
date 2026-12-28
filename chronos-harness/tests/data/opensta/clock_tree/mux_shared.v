module top(input a, input b, input sel, input d, output q);
  wire ck, launched;
  MUX2 mux (.A(a), .B(b), .S(sel), .Z(ck));
  DFF launch (.CK(ck), .D(d), .Q(launched));
  DFF capture (.CK(ck), .D(launched), .Q(q));
endmodule
