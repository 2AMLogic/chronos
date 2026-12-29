module set_reset(ck, d, rn, sn, oe, q, reset_n);
  input ck, d, rn, sn, oe;
  output q, reset_n;
  TBUF refbuf (.A(rn), .EN(oe), .Y(reset_n));
  DFFSR ff (.CK(ck), .D(d), .RN(reset_n), .SN(sn), .Q(q));
endmodule
