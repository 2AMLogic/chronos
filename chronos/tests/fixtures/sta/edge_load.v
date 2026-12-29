module edge_load (a, b);
  input a;
  output b;
  wire n;
  INV u1 (.A(a), .ZN(n));
  INV u2 (.A(n), .ZN(b));
endmodule
