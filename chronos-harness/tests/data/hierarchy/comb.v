// Three levels: bus ports, part selects, concatenations and constants on
// child ports, ports left unconnected, and assignments that cross module
// boundaries. Written for this repository, MIT licensed.
module leaf (a, b, y, z, open_in, open_out);
  input a;
  input [1:0] b;
  output y;
  output [1:0] z;
  input open_in;
  output open_out;

  wire [3:0] w;

  NAND2 u_leaf ( .A(a), .B(b[1]), .ZN(w[3]) );
  INV u_inv ( .A(b[0]), .ZN(z[0]) );
  BUF u_buf ( .A(b[1]), .Z(z[1]) );
  BUF u_open ( .A(open_in), .Z(open_out) );
  assign y = w[3];
endmodule

module mid (i, o, p);
  input [3:0] i;
  output [1:0] o;
  output p;

  leaf u_leaf ( .a(i[3]), .b(i[2:1]), .y(p), .z(o), .open_in(), .open_out() );
endmodule

module top (x, t, q, r, s);
  input [1:0] x;
  input t;
  output [1:0] q;
  output r, s;

  wire n, m;
  wire [1:0] k;

  mid u_sub ( .i({x[1], t, x[0], 1'b1}), .o(q), .p(n) );
  assign m = n;
  BUF last ( .A(m), .Z(r) );
  mid u_two ( .i({m, x, t}), .o(k), .p() );
  NAND2 u_k ( .A(k[0]), .B(k[1]), .ZN(s) );
endmodule
