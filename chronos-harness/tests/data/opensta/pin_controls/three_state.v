module three_state(a, en, y);
  input a, en;
  output y;
  TBUF buf1 (.A(a), .EN(en), .Y(y));
endmodule
