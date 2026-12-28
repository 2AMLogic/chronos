module ideal_clock (ck, d, rn, q);
  input ck, d, rn;
  output q;
  wire q1;
  DFFR ff1 (.CK(ck), .D(d), .RN(rn), .Q(q1));
  DFFR ff2 (.CK(ck), .D(q1), .RN(rn), .Q(q));
endmodule
