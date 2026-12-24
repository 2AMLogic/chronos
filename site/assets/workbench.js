/* chronos.2amlogic.com interactive static timing analysis workbench.
 * Drives chronos_wasm.wasm inside workbench-worker.js using a zero-serde
 * section-delimited stdin protocol and renders real STA timing paths,
 * SPEF Elmore wire delays, NLDM cell arcs, and levelized SVG schematics.
 */
"use strict";

const STDCELLS_LIB = `/* chronos_test_stdcells.lib
 * Compact synthetic NLDM Liberty library (1 ps, 1 fF, 1 kohm, 1 nW).
 * MIT licensed, hand-written for chronos.
 */
library ( "chronos_test_stdcells" ) {
  delay_model : "table_lookup";
  time_unit : "1ps";
  capacitive_load_unit ( 1, ff );
  voltage_unit : "1V";
  current_unit : "1mA";
  pulling_resistance_unit ( 1, kohm );
  leakage_power_unit : "1nW";
  nom_process : 1.0;
  nom_voltage : 1.0;
  nom_temperature : 25.0;
  default_max_transition : 100.0;
  default_inout_pin_cap : 0.0;
  default_input_pin_cap : 0.0;
  default_output_pin_cap : 0.0;

  operating_conditions ( typical ) {
    process : 1.0;
    voltage : 1.0;
    temperature : 25.0;
  }
  default_operating_conditions : typical;

  input_threshold_pct_rise : 50.0;
  input_threshold_pct_fall : 50.0;
  output_threshold_pct_rise : 50.0;
  output_threshold_pct_fall : 50.0;
  slew_lower_threshold_pct_rise : 20.0;
  slew_upper_threshold_pct_rise : 80.0;
  slew_lower_threshold_pct_fall : 20.0;
  slew_upper_threshold_pct_fall : 80.0;
  slew_derate_from_library : 1.0;

  lu_table_template ( delay_2x2 ) {
    variable_1 : input_net_transition;
    variable_2 : total_output_net_capacitance;
    index_1 ( "5.0, 50.0" );
    index_2 ( "1.0, 20.0" );
  }

  lu_table_template ( constraint_2x2 ) {
    variable_1 : related_pin_transition;
    variable_2 : constrained_pin_transition;
    index_1 ( "5.0, 50.0" );
    index_2 ( "5.0, 50.0" );
  }

  /* Inverter: cell_rise = 20 + 0.40*slew + 0.8*load, cell_fall = 15 + 0.30*slew + 0.6*load */
  cell ( INV ) {
    area : 1.0;
    pin ( A ) {
      direction : "input";
      capacitance : 2.0;
      rise_capacitance : 2.0;
      fall_capacitance : 2.0;
      max_transition : 100.0;
    }
    pin ( ZN ) {
      direction : "output";
      function : "A'";
      max_capacitance : 50.0;
      max_transition : 100.0;
      timing () {
        related_pin : "A";
        timing_sense : negative_unate;
        timing_type : combinational;
        cell_rise ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "22.8, 38.0", "40.8, 56.0" );
        }
        cell_fall ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "17.1, 28.5", "30.6, 42.0" );
        }
        rise_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
        fall_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
      }
    }
  }

  /* Buffer: cell_rise = cell_fall = 14 + 0.30*slew + 0.6*load */
  cell ( BUF ) {
    area : 2.0;
    pin ( A ) {
      direction : "input";
      capacitance : 2.0;
      max_transition : 100.0;
    }
    pin ( Z ) {
      direction : "output";
      function : "A";
      max_capacitance : 50.0;
      max_transition : 100.0;
      timing () {
        related_pin : "A";
        timing_sense : positive_unate;
        timing_type : combinational;
        cell_rise ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "16.1, 27.5", "29.6, 41.0" );
        }
        cell_fall ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "16.1, 27.5", "29.6, 41.0" );
        }
        rise_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
        fall_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
      }
    }
  }

  /* 2-input NAND */
  cell ( NAND2 ) {
    area : 2.0;
    pin ( A ) {
      direction : "input";
      capacitance : 2.0;
      max_transition : 100.0;
    }
    pin ( B ) {
      direction : "input";
      capacitance : 2.0;
      max_transition : 100.0;
    }
    pin ( ZN ) {
      direction : "output";
      function : "(A B)'";
      max_capacitance : 50.0;
      max_transition : 100.0;
      timing () {
        related_pin : "A";
        timing_sense : negative_unate;
        timing_type : combinational;
        cell_rise ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "14.1, 25.5", "27.6, 39.0" );
        }
        cell_fall ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "10.75, 20.25", "22.0, 31.5" );
        }
        rise_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
        fall_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
      }
      timing () {
        related_pin : "B";
        timing_sense : negative_unate;
        timing_type : combinational;
        cell_rise ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "14.1, 25.5", "27.6, 39.0" );
        }
        cell_fall ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "10.75, 20.25", "22.0, 31.5" );
        }
        rise_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
        fall_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
      }
    }
  }

  /* 2:1 Multiplexer: data positive_unate, select non_unate */
  cell ( MUX2 ) {
    area : 4.0;
    pin ( A ) {
      direction : "input";
      capacitance : 2.0;
      max_transition : 100.0;
    }
    pin ( B ) {
      direction : "input";
      capacitance : 2.0;
      max_transition : 100.0;
    }
    pin ( S ) {
      direction : "input";
      capacitance : 2.5;
      max_transition : 100.0;
    }
    pin ( Z ) {
      direction : "output";
      function : "(A S') + (B S)";
      max_capacitance : 50.0;
      max_transition : 100.0;
      timing () {
        related_pin : "A";
        timing_sense : positive_unate;
        timing_type : combinational;
        cell_rise ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "20.2, 33.5", "33.7, 47.0" );
        }
        cell_fall ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "17.85, 29.25", "29.1, 40.5" );
        }
        rise_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
        fall_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
      }
      timing () {
        related_pin : "B";
        timing_sense : positive_unate;
        timing_type : combinational;
        cell_rise ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "20.2, 33.5", "33.7, 47.0" );
        }
        cell_fall ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "17.85, 29.25", "29.1, 40.5" );
        }
        rise_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
        fall_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
      }
      timing () {
        related_pin : "S";
        timing_sense : non_unate;
        timing_type : combinational;
        cell_rise ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "24.7, 38.0", "42.7, 56.0" );
        }
        cell_fall ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "22.35, 33.75", "38.1, 49.5" );
        }
        rise_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
        fall_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
      }
    }
  }

  /* Positive-edge-triggered D flip-flop */
  cell ( DFF ) {
    area : 6.0;
    ff ( IQ, IQN ) {
      clocked_on : "CK";
      next_state : "D";
    }
    pin ( CK ) {
      direction : "input";
      clock : true;
      capacitance : 1.5;
      max_transition : 100.0;
    }
    pin ( D ) {
      direction : "input";
      capacitance : 2.0;
      max_transition : 100.0;
      timing () {
        related_pin : "CK";
        timing_type : setup_rising;
        rise_constraint ( constraint_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "5.0, 50.0" );
          values ( "9.25, 20.5", "9.25, 20.5" );
        }
        fall_constraint ( constraint_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "5.0, 50.0" );
          values ( "7.0, 16.0", "7.0, 16.0" );
        }
      }
      timing () {
        related_pin : "CK";
        timing_type : hold_rising;
        rise_constraint ( constraint_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "5.0, 50.0" );
          values ( "3.5, 8.0", "3.5, 8.0" );
        }
        fall_constraint ( constraint_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "5.0, 50.0" );
          values ( "2.5, 7.0", "2.5, 7.0" );
        }
      }
    }
    pin ( Q ) {
      direction : "output";
      function : "IQ";
      max_capacitance : 50.0;
      max_transition : 100.0;
      timing () {
        related_pin : "CK";
        timing_sense : non_unate;
        timing_type : rising_edge;
        cell_rise ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "27.1, 38.5", "40.6, 52.0" );
        }
        cell_fall ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "24.1, 35.5", "37.6, 49.0" );
        }
        rise_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
        fall_transition ( delay_2x2 ) {
          index_1 ( "5.0, 50.0" );
          index_2 ( "1.0, 20.0" );
          values ( "11.5, 21.0", "20.5, 30.0" );
        }
      }
    }
  }
}
`;

const PRESETS = {
  rc_pipeline: {
    top: "rc_pipeline",
    defaultClockPs: 80,
    verilog: `// rc_pipeline: two-flop pipeline whose clock and data nets carry extracted RC trees.
//
//   clk -> ckbuf -> ck -+-> ff1/CK         din -> ff1/D
//                       +-> ff2/CK
//   ff1/Q -> tap -+-> u1 -> n1 -> ff2/D    ff2/Q -> dout
//                 +-> tap (output port)
module rc_pipeline (clk, din, dout, tap);
  input  clk, din;
  output dout, tap;

  wire ck, n1;

  BUF ckbuf ( .A(clk), .Z(ck) );
  DFF ff1   ( .CK(ck), .D(din), .Q(tap) );
  INV u1    ( .A(tap), .ZN(n1) );
  DFF ff2   ( .CK(ck), .D(n1),  .Q(dout) );
endmodule
`,
    sdc: `# rc_pipeline.sdc
# 80 ps propagated clock on clk; SPEF supplies wire R and C on ck, tap, and n1.
create_clock -name clk -period 80 -waveform {0 40} [get_ports clk]
set_propagated_clock [get_clocks clk]

set_input_transition 20 [get_ports clk]
set_input_transition 20 [get_ports din]
set_input_delay 40 -clock clk [get_ports din]

set_load -pin_load 3 [get_ports tap]
set_load -pin_load 10 [get_ports dout]
set_load 2 [get_nets dout]

set_output_delay 5 -clock clk [get_ports dout]
set_output_delay -min 2 -clock clk [get_ports dout]
set_output_delay 5 -clock clk [get_ports tap]
set_output_delay -min 2 -clock clk [get_ports tap]
`,
    spef: `*SPEF "IEEE 1481-1999"
*DESIGN "rc_pipeline"
*DATE "synthetic"
*VENDOR "chronos"
*PROGRAM "written by hand"
*VERSION "1"
*DESIGN_FLOW "PIN_CAP NONE"
*DIVIDER /
*DELIMITER :
*BUS_DELIMITER [ ]
*T_UNIT 1 PS
*C_UNIT 1 FF
*R_UNIT 1 KOHM
*L_UNIT 1 HENRY

*NAME_MAP
*1 ck
*2 tap
*3 n1

// Branched clock tree: ckbuf/Z -> ck:1 -> {ff1/CK, ff2/CK}
*D_NET *1 4.5
*CONN
*I ckbuf:Z O
*I ff1:CK I
*I ff2:CK I
*CAP
1 *1:1 2
2 ff1:CK 1
3 ff2:CK 1.5
*RES
1 ckbuf:Z *1:1 0.5
2 *1:1 ff1:CK 1
3 *1:1 ff2:CK 2
*END

// Branched data net with 1 fF coupling capacitor between tap:1 and n1:1
*D_NET *2 4.5
*CONN
*I ff1:Q O
*I u1:A I
*P *2 O
*CAP
1 *2:1 2
2 u1:A 1
3 *2 0.5
4 *2:1 *3:1 1
*RES
1 ff1:Q *2:1 0.5
2 *2:1 u1:A 1
3 *2:1 *2 2
*END

// Inverter output net feeding ff2/D
*D_NET *3 3
*CONN
*I u1:ZN O
*I ff2:D I
*CAP
1 *3:1 1.5
2 ff2:D 0.5
3 *2:1 *3:1 1
*RES
1 u1:ZN *3:1 1
2 *3:1 ff2:D 1
*END
`
  },

  reg_to_reg: {
    top: "reg_to_reg",
    defaultClockPs: 100,
    verilog: `// reg_to_reg: two-flop pipeline with asymmetric buffered clock tree skew.
//
//   clk -> ckbuf1 -> clk1 -> ff1/CK        din -> ff1/D
//   clk -> ckbuf2 -> clk2 -> ff2/CK
//   ff1/Q -> u1 -> ubuf -> ff2/D           ff2/Q -> dout
module reg_to_reg (clk, din, dout);
  input  clk, din;
  output dout;

  wire clk1, clk2, q1, n1, n2;

  BUF ckbuf1 ( .A(clk),  .Z(clk1) );
  BUF ckbuf2 ( .A(clk),  .Z(clk2) );

  DFF ff1    ( .CK(clk1), .D(din), .Q(q1) );
  INV u1     ( .A(q1),    .ZN(n1) );
  BUF ubuf   ( .A(n1),    .Z(n2)  );
  DFF ff2    ( .CK(clk2), .D(n2),  .Q(dout) );
endmodule
`,
    sdc: `# reg_to_reg.sdc
# 100 ps propagated clock; ckbuf2 drives 9 fF vs ckbuf1's 3 fF for helpful capture skew.
create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]
set_propagated_clock [get_clocks clk]

set_input_transition 20 [get_ports clk]
set_input_transition 20 [get_ports din]
set_input_delay 50 -clock clk [get_ports din]

set_load 3 [get_nets clk1]
set_load 9 [get_nets clk2]
set_load 2 [get_nets q1]
set_load 2 [get_nets n1]
set_load 3 [get_nets n2]

set_load -pin_load 10 [get_ports dout]
set_load 2 [get_nets dout]

set_output_delay 10 -clock clk [get_ports dout]
set_output_delay -min 20 -clock clk [get_ports dout]
`,
    spef: ""
  },

  comb_mux_adder: {
    top: "comb_mux_adder",
    defaultClockPs: 100,
    verilog: `// comb_mux_adder: 2:1 MUX feeding a half-adder built from NAND2 gates.
// Exercises positive_unate (MUX data, BUF), negative_unate (NAND2), and non_unate (MUX select).
module comb_mux_adder (a, b, sel, ci, sum, cout);
  input  a, b, sel, ci;
  output sum, cout;

  wire m, n, n1, p, q;

  MUX2  umux ( .A(a),  .B(b),  .S(sel), .Z(m)    );
  BUF   ubuf ( .A(m),  .Z(n)                     );

  NAND2 un1  ( .A(n),  .B(ci), .ZN(n1)   );
  NAND2 up   ( .A(n),  .B(n1), .ZN(p)    );
  NAND2 uq   ( .A(ci), .B(n1), .ZN(q)    );
  NAND2 usum ( .A(p),  .B(q),  .ZN(sum)  );
  NAND2 uc   ( .A(n1), .B(n1), .ZN(cout) );
endmodule
`,
    sdc: `# comb_mux_adder.sdc
# Staggered input arrivals make non_unate sel compete against data inputs a, b, ci.
create_clock -name vclk -period 100 -waveform {0 50}

set_input_transition 20 [all_inputs]
set_input_delay 20 -clock vclk [get_ports a]
set_input_delay 30 -clock vclk [get_ports b]
set_input_delay 40 -clock vclk [get_ports sel]
set_input_delay 10 -clock vclk [get_ports ci]

set_load -pin_load 8 [get_ports sum]
set_load -pin_load 6 [get_ports cout]

set_output_delay 60 -clock vclk [all_outputs]
set_output_delay -min 20 -clock vclk [all_outputs]
`,
    spef: ""
  },

  inv_chain: {
    top: "inv_chain",
    defaultClockPs: 100,
    verilog: `// inv_chain: 4-stage inverter chain with explicit lumped wire capacitances.
//   in1 -> u1 -> n1 -> u2 -> n2 -> u3 -> n3 -> u4 -> out1
module inv_chain (in1, out1);
  input  in1;
  output out1;

  wire n1, n2, n3;

  INV u1 ( .A(in1), .ZN(n1)   );
  INV u2 ( .A(n1),  .ZN(n2)   );
  INV u3 ( .A(n2),  .ZN(n3)   );
  INV u4 ( .A(n3),  .ZN(out1) );
endmodule
`,
    sdc: `# inv_chain.sdc
# 100 ps virtual clock; fails setup at 100 ps, meets setup above 217.5 ps.
create_clock -name vclk -period 100 -waveform {0 50}

set_input_delay 50 -clock vclk [get_ports in1]
set_input_transition 20 [get_ports in1]

set_load 4 [get_nets n1]
set_load 4 [get_nets n2]
set_load 4 [get_nets n3]
set_load 4 [get_nets out1]
set_load -pin_load 10 [get_ports out1]

set_output_delay 50 -clock vclk [get_ports out1]
set_output_delay -min 30 -clock vclk [get_ports out1]
`,
    spef: ""
  }
};

const state = {
  presetKey: "rc_pipeline",
  activeTab: "path",
  buffers: {
    verilog: "",
    sdc: "",
    spef: "",
    liberty: STDCELLS_LIB
  },
  top: "rc_pipeline",
  clockPs: 80,
  lastResponse: null,
  selectedPathIndex: 0,
  selectedBlockKey: null,
  worker: null,
  reqCounter: 0,
  inFlightId: null,
  queuedRun: null,
  wasmBytes: 0
};

const dom = {};

function isBufferTab(tab) {
  return tab === "verilog" || tab === "sdc" || tab === "spef" || tab === "liberty";
}

function bindDom() {
  dom.engineStatus = document.getElementById("engine-status");
  dom.statusText = document.getElementById("status-text");
  dom.statusMeta = document.getElementById("status-meta");
  dom.activeDesignBadge = document.getElementById("active-design-badge");
  dom.presetGrid = document.getElementById("preset-grid");
  dom.clockSlider = document.getElementById("clock-slider");
  dom.clockNumber = document.getElementById("clock-number");
  dom.clockFreq = document.getElementById("clock-freq-readout");
  dom.clockDomainInfo = document.getElementById("clock-domain-info");
  dom.resetPresetBtn = document.getElementById("reset-preset-btn");
  dom.errorBanner = document.getElementById("error-banner");

  dom.kpiStatusCard = document.getElementById("kpi-status-card");
  dom.kpiStatus = document.getElementById("kpi-status");
  dom.kpiEndpoints = document.getElementById("kpi-endpoints");
  dom.kpiWnsCard = document.getElementById("kpi-wns-card");
  dom.kpiWnsSetup = document.getElementById("kpi-wns-setup");
  dom.kpiTns = document.getElementById("kpi-tns");
  dom.kpiHoldMargin = document.getElementById("kpi-hold-margin");
  dom.kpiCritDelay = document.getElementById("kpi-crit-delay");
  dom.kpiDelaySplit = document.getElementById("kpi-delay-split");
  dom.kpiLevels = document.getElementById("kpi-levels");
  dom.kpiCounts = document.getElementById("kpi-counts");

  dom.svg = document.getElementById("timing-svg");
  dom.inspectorText = document.getElementById("inspector-text");
  dom.inspectorRight = document.getElementById("inspector-right");
  dom.endpointStrip = document.getElementById("endpoint-strip");

  dom.panePath = document.getElementById("pane-path");
  dom.paneEditor = document.getElementById("pane-editor");
  dom.selectedPathBadge = document.getElementById("selected-path-badge");
  dom.pathSummaryBar = document.getElementById("path-summary-bar");
  dom.stagesTbody = document.getElementById("stages-tbody");
  dom.captureSection = document.getElementById("capture-section");
  dom.captureSubhead = document.getElementById("capture-subhead");
  dom.captureTbody = document.getElementById("capture-tbody");

  dom.sourceEditor = document.getElementById("source-editor");
  dom.editorHint = document.getElementById("editor-hint");
  dom.wasmSizeReadout = document.getElementById("wasm-size-readout");
  dom.reanalyzeBtn = document.getElementById("reanalyze-btn");
  dom.copyJsonBtn = document.getElementById("copy-json-btn");
  dom.tabBtns = Array.from(document.querySelectorAll(".tab-btn"));
}

function fmtPs(val, signed = false) {
  if (val === null || val === undefined || !Number.isFinite(val)) return "--";
  const rounded = Math.abs(val) < 1e-6 ? 0 : val;
  const fixed = Number.isInteger(Math.round(rounded * 100) / 100)
    ? rounded.toFixed(2)
    : rounded.toFixed(3).replace(/0$/, "");
  if (signed && rounded >= 0) return `+${fixed}`;
  return fixed;
}

function fmtNum(val, digits = 2) {
  if (val === null || val === undefined || !Number.isFinite(val)) return "--";
  return val.toFixed(digits);
}

function updateFreqReadout(periodPs) {
  if (!Number.isFinite(periodPs) || periodPs <= 0) {
    dom.clockFreq.textContent = "-- GHz";
    return;
  }
  const ghz = 1000.0 / periodPs;
  dom.clockFreq.textContent = `${ghz.toFixed(2)} GHz`;
}

function rewriteSdcClockPeriod(sdc, newPeriod) {
  const cleanP = Number(newPeriod.toFixed(3));
  const halfP = Number((newPeriod / 2).toFixed(3));
  return sdc.replace(
    /(create_clock\b[^\n]*?-period\s+)([0-9]+(?:\.[0-9]+)?)([^\n]*)/g,
    (_full, prefix, _oldP, rest) => {
      const updatedRest = rest.replace(
        /(-waveform\s*\{\s*0(?:\.0+)?\s+)([0-9]+(?:\.[0-9]+)?)(\s*\})/,
        `$1${halfP}$3`
      );
      return `${prefix}${cleanP}${updatedRest}`;
    }
  );
}

function buildStdinPayload(clockOverridePs) {
  const clockField =
    clockOverridePs !== null && clockOverridePs !== undefined && Number.isFinite(clockOverridePs)
      ? String(clockOverridePs)
      : "";
  return [
    "===TOP===",
    "",
    "===CLOCK_PS===",
    clockField,
    "===LIBERTY===",
    state.buffers.liberty,
    "===VERILOG===",
    state.buffers.verilog,
    "===SDC===",
    state.buffers.sdc,
    "===SPEF===",
    state.buffers.spef
  ].join("\n");
}

function flushEditorToState() {
  if (isBufferTab(state.activeTab)) {
    state.buffers[state.activeTab] = dom.sourceEditor.value;
  }
}

function syncEditorFromState() {
  if (!isBufferTab(state.activeTab)) {
    dom.panePath.hidden = false;
    dom.paneEditor.hidden = true;
    return;
  }
  dom.panePath.hidden = true;
  dom.paneEditor.hidden = false;
  dom.sourceEditor.value = state.buffers[state.activeTab] || "";
  if (state.activeTab === "spef") {
    dom.sourceEditor.placeholder =
      "// Optional IEEE 1481-1999 SPEF (*SPEF ... *D_NET ...).\n// Leave blank for lumped net capacitance from Liberty + SDC.";
  } else {
    dom.sourceEditor.placeholder = "";
  }
  const labels = {
    verilog: "Verilog (.v)",
    sdc: "SDC (.sdc)",
    spef: "SPEF (.spef)",
    liberty: "Liberty (.lib)"
  };
  dom.editorHint.textContent = `Editing ${labels[state.activeTab]} buffer. Press Cmd/Ctrl+Enter or click Re-analyze.`;
}

function setStatus(kind, text, metaText) {
  dom.engineStatus.setAttribute("data-state", kind);
  dom.statusText.textContent = text;
  if (metaText !== undefined) {
    dom.statusMeta.textContent = metaText;
  }
}

function requestAnalysis(clockOverridePs) {
  const payload = buildStdinPayload(clockOverridePs);
  if (state.inFlightId !== null) {
    state.queuedRun = { payload };
    return;
  }
  dispatchPayload(payload);
}

function dispatchPayload(payload) {
  const id = ++state.reqCounter;
  state.inFlightId = id;
  state.worker.postMessage({
    id,
    type: "analyze",
    payload
  });
}

function initWorker() {
  state.worker = new Worker("./assets/workbench-worker.js");
  state.worker.onmessage = (ev) => {
    const msg = ev.data || {};
    if (msg.wasmBytes && msg.wasmBytes > 0) {
      state.wasmBytes = msg.wasmBytes;
      dom.wasmSizeReadout.textContent = `chronos_wasm.wasm (${(msg.wasmBytes / 1024).toFixed(1)} KB)`;
    }
    if (msg.type === "ready") {
      setStatus("ready", "WASM · READY", "");
      requestAnalysis(state.clockPs);
      return;
    }
    if (msg.id === state.inFlightId) {
      state.inFlightId = null;
    }
    if (msg.type === "result") {
      dom.errorBanner.hidden = true;
      dom.errorBanner.textContent = "";
      setStatus("ready", "WASM · READY", `${msg.wallMs.toFixed(1)} ms`);
      handleAnalysisResponse(msg.response);
    } else if (msg.type === "error") {
      dom.errorBanner.hidden = false;
      dom.errorBanner.textContent = `chronos diagnostic: ${msg.error}`;
      setStatus("error", "WASM · DIAGNOSTIC", "");
    }

    if (state.queuedRun && state.inFlightId === null) {
      const next = state.queuedRun;
      state.queuedRun = null;
      dispatchPayload(next.payload);
    }
  };
  state.worker.onerror = (err) => {
    setStatus("error", "WORKER ERROR", "");
    dom.errorBanner.hidden = false;
    dom.errorBanner.textContent = `Web Worker failure: ${err.message || String(err)}`;
  };
  const initId = ++state.reqCounter;
  state.worker.postMessage({
    id: initId,
    type: "init",
    wasmUrl: new URL("./assets/wasm/chronos_wasm.wasm", window.location.href).href
  });
}

function loadPreset(key) {
  const preset = PRESETS[key];
  if (!preset) return;
  state.presetKey = key;
  state.top = preset.top;
  state.clockPs = preset.defaultClockPs;
  state.buffers.verilog = preset.verilog;
  state.buffers.sdc = preset.sdc;
  state.buffers.spef = preset.spef;
  state.buffers.liberty = STDCELLS_LIB;
  state.selectedPathIndex = 0;
  state.selectedBlockKey = null;

  for (const btn of dom.presetGrid.querySelectorAll(".preset-btn")) {
    btn.classList.toggle("active", btn.dataset.preset === key);
  }
  dom.clockSlider.value = String(Math.min(260, Math.max(20, preset.defaultClockPs)));
  dom.clockNumber.value = String(preset.defaultClockPs);
  updateFreqReadout(preset.defaultClockPs);
  syncEditorFromState();

  if (state.worker) {
    requestAnalysis(state.clockPs);
  }
}

function handleAnalysisResponse(resp) {
  const prevPath =
    state.lastResponse && state.lastResponse.paths[state.selectedPathIndex]
      ? state.lastResponse.paths[state.selectedPathIndex]
      : null;

  state.lastResponse = resp;
  dom.activeDesignBadge.textContent = `${resp.design}${resp.has_spef ? ` · ${resp.spef_net_count} SPEF RC` : " · lumped"}`;

  // Preserve user-selected endpoint across slider sweeps when that endpoint+analysis still exists.
  let nextIdx = 0;
  if (prevPath && resp.paths.length > 0 && state.selectedPathIndex > 0) {
    const found = resp.paths.findIndex(
      (p) => p.endpoint === prevPath.endpoint && p.analysis === prevPath.analysis
    );
    if (found >= 0) nextIdx = found;
  }
  state.selectedPathIndex = nextIdx;

  const sum = resp.summary;
  if (sum.clock_period_ps !== null && Number.isFinite(sum.clock_period_ps)) {
    state.clockPs = sum.clock_period_ps;
    dom.clockNumber.value = String(Number(sum.clock_period_ps.toFixed(3)));
    dom.clockSlider.value = String(Math.min(260, Math.max(20, sum.clock_period_ps)));
    updateFreqReadout(sum.clock_period_ps);
    const mode = sum.clock_propagated ? "propagated" : "ideal";
    dom.clockDomainInfo.textContent = `${sum.clock_name || "clock"}: ${fmtPs(sum.clock_period_ps)} ps (${mode})`;
  } else {
    dom.clockDomainInfo.textContent = "No clock defined";
  }

  renderKpis(resp);
  renderEndpoints(resp);
  renderTimingGraphSvg(resp);
  renderPathTables(resp);
}

function renderKpis(resp) {
  const s = resp.summary;
  const violated = resp.status === "VIOLATED";
  const met = resp.status === "MET";

  dom.kpiStatusCard.setAttribute("data-alert", violated ? "violated" : met ? "met" : "neutral");
  dom.kpiStatus.textContent = resp.status;
  dom.kpiStatus.className = `ro-v ${violated ? "val-violated" : met ? "val-met" : ""}`;
  const passingCount = Math.max(0, s.endpoint_count - s.violating_endpoint_count);
  dom.kpiEndpoints.textContent = `(${passingCount}/${s.endpoint_count})`;

  const setupBad = s.wns_setup_ps < 0;
  dom.kpiWnsCard.setAttribute("data-alert", setupBad ? "violated" : "neutral");
  dom.kpiWnsSetup.textContent = `${fmtPs(s.worst_setup_slack_ps, true)} ps`;
  dom.kpiWnsSetup.className = `ro-v ${setupBad ? "val-violated" : "val-met"}`;

  const tnsBad = s.tns_ps < 0;
  dom.kpiTns.textContent = `${fmtPs(s.tns_ps)} ps`;
  dom.kpiTns.className = `ro-v ${tnsBad ? "val-violated" : "val-met"}`;
  dom.kpiHoldMargin.textContent = `/ hold ${fmtPs(s.worst_hold_slack_ps, true)} ps`;

  dom.kpiCritDelay.textContent =
    s.critical_path_delay_ps !== null ? `${fmtPs(s.critical_path_delay_ps)} ps` : "--";
  dom.kpiDelaySplit.textContent =
    s.critical_cell_delay_ps !== null
      ? `(${fmtPs(s.critical_cell_delay_ps)}c/${fmtPs(s.critical_wire_delay_ps)}w)`
      : "";

  dom.kpiLevels.textContent = `${s.topological_levels}`;
  dom.kpiCounts.textContent = `(${s.cell_count}c/${s.net_count}n)`;
}

function renderEndpoints(resp) {
  dom.endpointStrip.innerHTML = "";
  const label = document.createElement("span");
  label.className = "endpoint-strip-label";
  label.textContent = "ENDPOINTS";
  dom.endpointStrip.appendChild(label);

  if (!resp.paths.length) {
    const empty = document.createElement("span");
    empty.className = "mono";
    empty.style.color = "var(--fog-400)";
    empty.style.fontSize = "12px";
    empty.textContent = "No constrained timing endpoints.";
    dom.endpointStrip.appendChild(empty);
    return;
  }

  resp.paths.forEach((p, idx) => {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `ep-btn${idx === state.selectedPathIndex ? " active" : ""}`;
    btn.dataset.status = p.status;

    const tag = p.check_type.toUpperCase();
    const slackCls = p.slack_ps < 0 ? "val-violated" : "val-met";
    btn.innerHTML = `<span>${escapeHtml(p.endpoint)}</span><span style="color:var(--fog-400)">[${tag}]</span><span class="${slackCls}">${fmtPs(p.slack_ps, true)} ps</span>`;
    btn.addEventListener("click", () => {
      state.selectedPathIndex = idx;
      renderEndpoints(resp);
      renderTimingGraphSvg(resp);
      renderPathTables(resp);
    });
    dom.endpointStrip.appendChild(btn);
  });
}

function renderPathTables(resp) {
  const path = resp.paths[state.selectedPathIndex];
  dom.stagesTbody.innerHTML = "";
  dom.captureTbody.innerHTML = "";

  if (!path) {
    dom.selectedPathBadge.textContent = "no constrained path";
    dom.pathSummaryBar.textContent = "Add clock and endpoint constraints in SDC to trace paths.";
    dom.captureSection.hidden = true;
    return;
  }

  const slackCls = path.slack_ps < 0 ? "val-violated" : "val-met";
  dom.selectedPathBadge.textContent = `${path.startpoint} -> ${path.endpoint} (${path.check_type.toUpperCase()} / ${path.analysis.toUpperCase()})`;

  const adjSummary = path.adjustments
    .map((a) => `${a.label} (${fmtPs(a.delay_ps, true)} ps)`)
    .join(", ");

  dom.pathSummaryBar.innerHTML = [
    `<span>Start: <strong style="color:var(--fog-200)">${escapeHtml(path.startpoint)}</strong> &rarr; End: <strong style="color:var(--fog-200)">${escapeHtml(path.endpoint)}</strong></span>`,
    `<span>Clock: <strong style="color:var(--neon-cyan)">${escapeHtml(path.clock)}</strong> | Capture Edge: <strong>${fmtPs(path.capture_ps)} ps</strong>${adjSummary ? ` | ${escapeHtml(adjSummary)}` : ""}</span>`,
    `<span>Arrival: <strong>${fmtPs(path.arrival_ps)} ps</strong> | Required: <strong>${fmtPs(path.required_ps)} ps</strong> | Slack: <strong class="${slackCls}">${fmtPs(path.slack_ps, true)} ps (${path.status})</strong></span>`
  ].join("");

  path.stages.forEach((st, idx) => {
    const isLast = idx === path.stages.length - 1;
    const tr = document.createElement("tr");
    if (isLast) {
      tr.className = path.slack_ps < 0 ? "row-violated-end" : "row-met-end";
    } else if (st.segment === "data") {
      tr.className = "row-data";
    }

    const edgeGlyph = st.transition === "rise" ? "^R" : "vF";
    const edgeCls = st.transition === "rise" ? "edge-rise" : "edge-fall";
    const roleLabel = st.segment === "clock_launch" ? "CLK" : "DAT";
    const roleCls = st.segment === "clock_launch" ? "role-clk" : "role-data";

    const wireStr = st.wire_delay_ps > 0 ? `+${fmtPs(st.wire_delay_ps)}` : "0.00";
    const wireStyle = st.wire_delay_ps > 0 ? ' style="color:var(--neon-orange)"' : ' style="color:var(--fog-400)"';
    const cellStr = st.cell_delay_ps > 0 ? `+${fmtPs(st.cell_delay_ps)}` : "0.00";
    const cellStyle = st.cell_delay_ps > 0 ? ' style="color:var(--fog-200)"' : ' style="color:var(--fog-400)"';

    tr.innerHTML = [
      `<td title="net: ${st.net_name ? escapeHtml(st.net_name) : "--"}"><strong>${escapeHtml(st.pin)}</strong></td>`,
      `<td style="color:var(--fog-400)">${escapeHtml(st.cell_type)}</td>`,
      `<td><span class="role-badge ${roleCls}">${roleLabel}</span></td>`,
      `<td class="${edgeCls}">${edgeGlyph}</td>`,
      `<td class="num"${wireStyle}>${wireStr}</td>`,
      `<td class="num"${cellStyle}>${cellStr}</td>`,
      `<td class="num">${st.cap_ff !== null ? fmtPs(st.cap_ff) : "--"}</td>`,
      `<td class="num">${fmtPs(st.slew_ps)}</td>`,
      `<td class="num"><strong>${fmtPs(st.arrival_ps)}</strong></td>`,
      `<td class="num">${st.required_ps !== null ? fmtPs(st.required_ps) : "--"}</td>`,
      `<td class="num ${slackCls}"><strong>${st.slack_ps !== null ? fmtPs(st.slack_ps, true) : "--"}</strong></td>`
    ].join("");
    dom.stagesTbody.appendChild(tr);
  });

  if (path.capture_stages && path.capture_stages.length > 0) {
    dom.captureSection.hidden = false;
    dom.captureSubhead.textContent = `Capture Clock Network (${path.clock} -> ${path.capture_stages[path.capture_stages.length - 1].pin}) [units: ps, fF]`;
    path.capture_stages.forEach((st) => {
      const tr = document.createElement("tr");
      const edgeGlyph = st.transition === "rise" ? "^R" : "vF";
      const edgeCls = st.transition === "rise" ? "edge-rise" : "edge-fall";
      const wireStr = st.wire_delay_ps > 0 ? `+${fmtPs(st.wire_delay_ps)}` : "0.00";
      const cellStr = st.cell_delay_ps > 0 ? `+${fmtPs(st.cell_delay_ps)}` : "0.00";
      tr.innerHTML = [
        `<td><strong>${escapeHtml(st.pin)}</strong></td>`,
        `<td style="color:var(--fog-400)">${escapeHtml(st.cell_type)}</td>`,
        `<td><span class="role-badge role-clk">CAPT</span></td>`,
        `<td class="${edgeCls}">${edgeGlyph}</td>`,
        `<td style="color:var(--fog-400)">${st.net_name ? escapeHtml(st.net_name) : "--"}</td>`,
        `<td class="num">${wireStr}</td>`,
        `<td class="num">${cellStr}</td>`,
        `<td class="num">${st.cap_ff !== null ? fmtPs(st.cap_ff) : "--"}</td>`,
        `<td class="num">${fmtPs(st.slew_ps)}</td>`,
        `<td class="num" style="color:var(--neon-cyan)"><strong>${fmtPs(st.arrival_ps)}</strong></td>`
      ].join("");
      dom.captureTbody.appendChild(tr);
    });
  } else {
    dom.captureSection.hidden = true;
  }
}

/* ============================================================================
 * Interactive Levelized SVG Timing Graph & Critical-Path Schematic Renderer
 * ============================================================================ */
function renderTimingGraphSvg(resp) {
  const nodes = resp.graph.nodes;
  const edges = resp.graph.edges;
  const checks = resp.graph.checks;
  const activePath = resp.paths[state.selectedPathIndex] || null;

  if (!nodes.length) {
    dom.svg.innerHTML = "";
    return;
  }

  // Active path vertex/edge highlight lookup.
  const activeDataVertices = new Set();
  const activeLaunchVertices = new Set();
  const activeCaptureVertices = new Set();
  const activeDataEdges = new Map(); // "u->v" => delay_ps
  const activeLaunchEdges = new Map();
  const activeCaptureEdges = new Map();

  if (activePath) {
    const st = activePath.stages;
    for (let i = 0; i < st.length; i++) {
      const vid = st[i].vertex_id;
      if (vid !== null && vid !== undefined) {
        if (st[i].segment === "clock_launch") activeLaunchVertices.add(vid);
        else activeDataVertices.add(vid);
      }
      if (i > 0 && st[i - 1].vertex_id !== null && vid !== null) {
        const key = `${st[i - 1].vertex_id}->${vid}`;
        const d = st[i].wire_delay_ps + st[i].cell_delay_ps;
        if (st[i].segment === "clock_launch") activeLaunchEdges.set(key, d);
        else activeDataEdges.set(key, d);
      }
    }
    const cst = activePath.capture_stages || [];
    for (let i = 0; i < cst.length; i++) {
      const vid = cst[i].vertex_id;
      if (vid !== null && vid !== undefined) activeCaptureVertices.add(vid);
      if (i > 0 && cst[i - 1].vertex_id !== null && vid !== null) {
        const key = `${cst[i - 1].vertex_id}->${vid}`;
        activeCaptureEdges.set(key, cst[i].wire_delay_ps + cst[i].cell_delay_ps);
      }
    }
  }

  const isPathViolated = activePath ? activePath.slack_ps < 0 : false;
  const activeMainColor = isPathViolated ? "#ff4d4d" : "#ffa028";

  // 1. Group pin/port vertices into visual Blocks (ports + cell instances).
  const blocks = [];
  const blockByKey = new Map();
  const vertexBlock = new Map();

  function ensureBlock(key, kind, title, subtitle) {
    if (!blockByKey.has(key)) {
      const b = {
        key,
        kind,
        title,
        subtitle,
        inPins: [],
        outPins: [],
        allNodes: [],
        col: 0,
        orderHint: blocks.length,
        isClockSourceOrBuf: false,
        worstSlack: null
      };
      blocks.push(b);
      blockByKey.set(key, b);
    }
    return blockByKey.get(key);
  }

  const clockPortNames = new Set();
  for (const clk of resp.clocks || []) {
    for (const s of clk.sources || []) clockPortNames.add(s);
  }

  for (const n of nodes) {
    let b;
    if (n.instance) {
      b = ensureBlock(`inst:${n.instance}`, "cell", n.instance, n.cell_type);
      if (n.direction === "output") b.outPins.push(n);
      else b.inPins.push(n);
    } else if (n.kind === "output_port") {
      b = ensureBlock(`port:${n.label}`, "output", n.label, "OUTPUT");
      b.inPins.push(n);
    } else {
      b = ensureBlock(`port:${n.label}`, "input", n.label, clockPortNames.has(n.label) ? "CLK IN" : "INPUT");
      b.outPins.push(n);
      if (clockPortNames.has(n.label)) b.isClockSourceOrBuf = true;
    }
    b.allNodes.push(n);
    if (n.worst_slack_ps !== null && (b.worstSlack === null || n.worst_slack_ps < b.worstSlack)) {
      b.worstSlack = n.worst_slack_ps;
    }
    vertexBlock.set(n.id, b);
  }

  // Sort cell input pins so data pins sit above clock pins (`CK`), keeping clock trunk on lower lane.
  for (const b of blocks) {
    b.inPins.sort((a, c) => {
      if (a.is_clock !== c.is_clock) return a.is_clock ? 1 : -1;
      return a.pin.localeCompare(c.pin);
    });
  }

  // Identify pure clock buffers (driven by clock port, feeding clock pins).
  for (const e of edges) {
    if (e.kind !== "net") continue;
    const fb = vertexBlock.get(e.from);
    const tb = vertexBlock.get(e.to);
    const toNode = nodes[e.to];
    if (fb && tb && fb.isClockSourceOrBuf && tb.kind === "cell" && !toNode.is_clock && tb.inPins.length === 1) {
      tb.isClockSourceOrBuf = true;
    }
  }

  // 2. Compute DAG column layering over Blocks across inter-block net edges.
  const blockPreds = new Map();
  const blockSuccs = new Map();
  for (const b of blocks) {
    blockPreds.set(b.key, new Set());
    blockSuccs.set(b.key, new Set());
  }
  for (const e of edges) {
    if (e.kind !== "net") continue;
    const fb = vertexBlock.get(e.from);
    const tb = vertexBlock.get(e.to);
    if (fb && tb && fb.key !== tb.key) {
      blockSuccs.get(fb.key).add(tb.key);
      blockPreds.get(tb.key).add(fb.key);
    }
  }

  // Kahn / relaxation pass with bounded iterations for safety.
  for (let iter = 0; iter < blocks.length + 2; iter++) {
    let changed = false;
    for (const b of blocks) {
      if (b.kind === "input") continue;
      for (const pk of blockPreds.get(b.key)) {
        const pb = blockByKey.get(pk);
        if (pb.col + 1 > b.col) {
          b.col = pb.col + 1;
          changed = true;
        }
      }
    }
    if (!changed) break;
  }

  const maxCol = blocks.reduce((m, b) => Math.max(m, b.col), 0);
  const cols = Array.from({ length: maxCol + 1 }, () => []);
  for (const b of blocks) cols[b.col].push(b);

  // 3. Vertical ordering within each column: data above pure clock lane, barycenter refinement.
  cols[0].sort((a, c) => {
    if (a.isClockSourceOrBuf !== c.isClockSourceOrBuf) return a.isClockSourceOrBuf ? 1 : -1;
    return a.orderHint - c.orderHint;
  });

  const blockRankY = new Map();
  cols[0].forEach((b, idx) => blockRankY.set(b.key, idx));

  for (let c = 1; c <= maxCol; c++) {
    cols[c].sort((a, b) => {
      if (a.isClockSourceOrBuf !== b.isClockSourceOrBuf) return a.isClockSourceOrBuf ? 1 : -1;
      const predsA = Array.from(blockPreds.get(a.key));
      const predsB = Array.from(blockPreds.get(b.key));
      const avgA = predsA.length
        ? predsA.reduce((acc, k) => acc + (blockRankY.get(k) ?? 0), 0) / predsA.length
        : a.orderHint;
      const avgB = predsB.length
        ? predsB.reduce((acc, k) => acc + (blockRankY.get(k) ?? 0), 0) / predsB.length
        : b.orderHint;
      if (Math.abs(avgA - avgB) > 0.01) return avgA - avgB;
      if (a.kind !== b.kind) return a.kind === "cell" ? -1 : 1;
      return a.orderHint - b.orderHint;
    });
    cols[c].forEach((b, idx) => blockRankY.set(b.key, idx));
  }

  // 4. Assign pixel geometry with generous inter-stage wiring channels.
  const marginX = 26;
  const marginY = 44;
  const colGap = maxCol >= 6 ? 218 : 234;
  const rowGap = 42;

  for (const b of blocks) {
    if (b.kind === "cell") {
      const pinRows = Math.max(b.inPins.length, b.outPins.length, 1);
      b.width = 114;
      b.headerH = 22;
      b.height = b.headerH + Math.max(pinRows * 24 + 12, 42);
    } else {
      b.width = 82;
      b.headerH = 0;
      b.height = 36;
    }
  }

  let maxColHeight = 0;
  const colHeights = cols.map((colBlocks) => {
    const h =
      colBlocks.reduce((acc, b) => acc + b.height, 0) +
      Math.max(0, colBlocks.length - 1) * rowGap;
    if (h > maxColHeight) maxColHeight = h;
    return h;
  });

  const pinCoords = new Map(); // vertexId => { x, y }
  const usableTop = 46;
  let maxVisualBottom = 0;

  cols.forEach((colBlocks, cIdx) => {
    const xBase = marginX + cIdx * colGap;
    let yCursor = usableTop + Math.max(0, (maxColHeight - colHeights[cIdx]) * 0.45);
    for (const b of colBlocks) {
      b.x = b.kind === "input" ? xBase + 10 : xBase;
      b.y = Math.round(yCursor);
      yCursor += b.height + rowGap;

      const visBottom = b.y + b.height + (b.kind === "cell" ? 26 : 8);
      if (visBottom > maxVisualBottom) maxVisualBottom = visBottom;

      if (b.kind === "cell") {
        const bodyH = b.height - b.headerH;
        b.inPins.forEach((p, idx) => {
          const py = b.y + b.headerH + ((idx + 1) * bodyH) / (b.inPins.length + 1);
          pinCoords.set(p.id, { x: b.x, y: Math.round(py) });
        });
        b.outPins.forEach((p, idx) => {
          const py = b.y + b.headerH + ((idx + 1) * bodyH) / (b.outPins.length + 1);
          pinCoords.set(p.id, { x: b.x + b.width, y: Math.round(py) });
        });
      } else if (b.kind === "input") {
        pinCoords.set(b.outPins[0].id, { x: b.x + b.width, y: Math.round(b.y + b.height / 2) });
      } else {
        pinCoords.set(b.inPins[0].id, { x: b.x, y: Math.round(b.y + b.height / 2) });
      }
    }
  });

  const svgWidth = Math.max(760, marginX * 2 + maxCol * colGap + 124);

  // 5. Assemble SVG layers: defs -> reticle -> background nets -> capture nets -> critical nets -> cell boxes -> internal arcs -> foreground pin labels -> active delay pills.
  const bgWires = [];
  const captureWires = [];
  const activeWires = [];
  const delayBadges = [];
  let lowerBusCount = 0;
  let maxBusBottom = maxVisualBottom;

  for (const e of edges) {
    if (e.kind !== "net") continue;
    const p1 = pinCoords.get(e.from);
    const p2 = pinCoords.get(e.to);
    if (!p1 || !p2) continue;

    const fb = vertexBlock.get(e.from);
    const tb = vertexBlock.get(e.to);
    const spanCols = fb && tb ? Math.abs(tb.col - fb.col) : 1;
    const key = `${e.from}->${e.to}`;

    const onData = activeDataEdges.has(key);
    const onLaunch = activeLaunchEdges.has(key);
    const onCapt = activeCaptureEdges.has(key);

    // Route multi-column clock / capture-clock trunks cleanly via an orthogonal rounded bus channel below all cells & NLDM badges.
    const useLowerClockBus =
      spanCols >= 2 && p2.x > p1.x + 60 && (onCapt || (fb && fb.isClockSourceOrBuf));

    let dPath;
    let badgeX;
    let badgeY;

    if (useLowerClockBus) {
      const trunkY = Math.max(maxVisualBottom + 20, Math.max(p1.y, p2.y) + 28) + lowerBusCount * 22;
      lowerBusCount += 1;
      if (trunkY + 18 > maxBusBottom) maxBusBottom = trunkY + 18;

      const xDrop = p1.x + 24;
      const xRise = p2.x - 26;
      const r = 10;
      dPath = [
        `M ${p1.x} ${p1.y}`,
        `L ${xDrop - r} ${p1.y}`,
        `Q ${xDrop} ${p1.y} ${xDrop} ${p1.y + r}`,
        `L ${xDrop} ${trunkY - r}`,
        `Q ${xDrop} ${trunkY} ${xDrop + r} ${trunkY}`,
        `L ${xRise - r} ${trunkY}`,
        `Q ${xRise} ${trunkY} ${xRise} ${trunkY - r}`,
        `L ${xRise} ${p2.y + r}`,
        `Q ${xRise} ${p2.y} ${xRise + r} ${p2.y}`,
        `L ${p2.x} ${p2.y}`
      ].join(" ");
      badgeX = Math.round((xDrop + xRise) / 2);
      badgeY = trunkY + 3;
    } else {
      const isLowOrigin = p1.y > usableTop + maxColHeight * 0.62;
      const bendY = spanCols >= 2 ? (isLowOrigin ? 38 : -36) : 0;
      const dx = Math.max(36, Math.abs(p2.x - p1.x) * 0.42);
      const cy1 = p1.y + bendY;
      const cy2 = p2.y + bendY;
      dPath = `M ${p1.x} ${p1.y} C ${p1.x + dx} ${cy1}, ${p2.x - dx} ${cy2}, ${p2.x} ${p2.y}`;
      const midX = Math.round((p1.x + p2.x) / 2);
      const midY = Math.round(0.125 * p1.y + 0.375 * cy1 + 0.375 * cy2 + 0.125 * p2.y);
      badgeX = midX;
      badgeY = midY - 9;
    }

    if (onData || onLaunch) {
      const delayVal = onData ? activeDataEdges.get(key) : activeLaunchEdges.get(key);
      const dash = onLaunch ? ' stroke-dasharray="6 3"' : "";
      activeWires.push(
        `<path d="${dPath}" fill="none" stroke="${activeMainColor}" stroke-width="2.4"${dash} marker-end="url(#arrow-crit)" />`
      );
      if (delayVal > 0.001 || e.has_spef) {
        const txt = delayVal > 0.001 ? `+${fmtPs(delayVal)}ps RC` : `${e.net_name} RC`;
        delayBadges.push({ x: badgeX, y: badgeY, text: txt, color: activeMainColor, kind: "wire" });
      }
    } else if (onCapt) {
      const delayVal = activeCaptureEdges.get(key);
      captureWires.push(
        `<path d="${dPath}" fill="none" stroke="#3ee0e8" stroke-width="1.7" stroke-dasharray="4 3" marker-end="url(#arrow-cyan)" />`
      );
      if (delayVal > 0.001) {
        delayBadges.push({
          x: badgeX,
          y: useLowerClockBus ? badgeY : badgeY + 20,
          text: `+${fmtPs(delayVal)}ps clk RC`,
          color: "#3ee0e8",
          kind: "wire"
        });
      }
    } else {
      const dash = e.has_spef ? ' stroke-dasharray="3 3"' : "";
      bgWires.push(
        `<path d="${dPath}" fill="none" stroke="#232a36" stroke-width="1.25"${dash} marker-end="url(#arrow-dim)" />`
      );
    }
  }

  const blockParts = [];

  // Render Blocks (Cells + I/O Ports), shortened clear internal arcs, and foreground pin labels.
  for (const b of blocks) {
    const hasCritData = b.allNodes.some((n) => activeDataVertices.has(n.id));
    const hasCritLaunch = b.allNodes.some((n) => activeLaunchVertices.has(n.id));
    const hasCapt = b.allNodes.some((n) => activeCaptureVertices.has(n.id));
    const isSelected = state.selectedBlockKey === b.key;

    let borderColor = "#232a36";
    let borderW = "1.2";
    if (hasCritData || hasCritLaunch) {
      borderColor = activeMainColor;
      borderW = "1.9";
    } else if (hasCapt) {
      borderColor = "#2aa8b0";
      borderW = "1.5";
    }
    if (isSelected) {
      borderW = "2.3";
    }

    blockParts.push(`<g class="svg-node-group" data-block-key="${escapeXml(b.key)}">`);

    if (b.kind === "cell") {
      blockParts.push(
        `<rect x="${b.x}" y="${b.y}" width="${b.width}" height="${b.height}" rx="2" fill="#10141b" stroke="${borderColor}" stroke-width="${borderW}" />`
      );
      blockParts.push(
        `<rect x="${b.x + 1}" y="${b.y + 1}" width="${b.width - 2}" height="${b.headerH}" fill="#161b24" />`
      );
      blockParts.push(
        `<line x1="${b.x}" y1="${b.y + b.headerH}" x2="${b.x + b.width}" y2="${b.y + b.headerH}" stroke="${borderColor}" stroke-width="1" />`
      );
      blockParts.push(
        `<text x="${b.x + 7}" y="${b.y + 15}" fill="#c6cdd6" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="11.5" font-weight="700">${escapeXml(b.title)}</text>`
      );
      blockParts.push(
        `<text x="${b.x + b.width - 7}" y="${b.y + 15}" text-anchor="end" fill="#ffa028" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="10">${escapeXml(b.subtitle)}</text>`
      );

      // Internal timing arcs shortened past left/right pin label bounding boxes so zero lines strike through pin names.
      for (const e of edges) {
        if (e.kind !== "arc") continue;
        if (vertexBlock.get(e.from) !== b || vertexBlock.get(e.to) !== b) continue;
        const p1 = pinCoords.get(e.from);
        const p2 = pinCoords.get(e.to);
        if (!p1 || !p2) continue;
        const fromNode = nodes[e.from];
        const toNode = nodes[e.to];
        const fromPinW = ((fromNode && fromNode.pin) ? fromNode.pin.length : 1) * 6.2;
        const toPinW = ((toNode && toNode.pin) ? toNode.pin.length : 1) * 6.2;
        const xStart = p1.x + (fromNode && fromNode.is_clock ? 11 : 9) + fromPinW + 5;
        const xEnd = p2.x - (9 + toPinW + 5);
        const xMid = (xStart + xEnd) * 0.5;
        const arcPath = `M ${xStart.toFixed(1)} ${p1.y} C ${xMid.toFixed(1)} ${p1.y}, ${xMid.toFixed(1)} ${p2.y}, ${xEnd.toFixed(1)} ${p2.y}`;

        const key = `${e.from}->${e.to}`;
        const onData = activeDataEdges.has(key);
        const onLaunch = activeLaunchEdges.has(key);
        const onCapt = activeCaptureEdges.has(key);

        if (onData || onLaunch) {
          const dVal = onData ? activeDataEdges.get(key) : activeLaunchEdges.get(key);
          blockParts.push(
            `<path d="${arcPath}" fill="none" stroke="${activeMainColor}" stroke-width="2" />`
          );
          if (dVal > 0.001) {
            delayBadges.push({
              x: Math.round(b.x + b.width / 2),
              y: b.y + b.height + 15,
              text: `+${fmtPs(dVal)}ps NLDM`,
              color: activeMainColor,
              kind: "cell"
            });
          }
        } else if (onCapt) {
          blockParts.push(
            `<path d="${arcPath}" fill="none" stroke="#3ee0e8" stroke-width="1.5" stroke-dasharray="3 2" />`
          );
        } else {
          blockParts.push(
            `<path d="${arcPath}" fill="none" stroke="#232a36" stroke-width="1" />`
          );
        }
      }

      // Pin pads
      for (const p of b.inPins) {
        const pt = pinCoords.get(p.id);
        const active =
          activeDataVertices.has(p.id) || activeLaunchVertices.has(p.id)
            ? activeMainColor
            : activeCaptureVertices.has(p.id)
            ? "#3ee0e8"
            : "#8d97a5";
        if (p.is_clock) {
          blockParts.push(
            `<polygon points="${pt.x},${pt.y - 4} ${pt.x + 6},${pt.y} ${pt.x},${pt.y + 4}" fill="none" stroke="${active}" stroke-width="1.2" />`
          );
        } else {
          blockParts.push(
            `<rect x="${pt.x - 3}" y="${pt.y - 3}" width="6" height="6" fill="${active}" />`
          );
        }
      }

      for (const p of b.outPins) {
        const pt = pinCoords.get(p.id);
        const active =
          activeDataVertices.has(p.id) || activeLaunchVertices.has(p.id)
            ? activeMainColor
            : activeCaptureVertices.has(p.id)
            ? "#3ee0e8"
            : "#8d97a5";
        blockParts.push(
          `<rect x="${pt.x - 3}" y="${pt.y - 3}" width="6" height="6" fill="${active}" />`
        );
      }

      // Foreground pin labels with halo stroke so internal arcs never bleed through text
      blockParts.push(
        `<g paint-order="stroke" stroke="#10141b" stroke-width="3.5" stroke-linejoin="round" style="paint-order: stroke fill;">`
      );
      for (const p of b.inPins) {
        const pt = pinCoords.get(p.id);
        const active =
          activeDataVertices.has(p.id) || activeLaunchVertices.has(p.id)
            ? activeMainColor
            : activeCaptureVertices.has(p.id)
            ? "#3ee0e8"
            : "#8d97a5";
        const lx = p.is_clock ? pt.x + 9 : pt.x + 7;
        blockParts.push(
          `<text x="${lx}" y="${pt.y + 3.5}" fill="${active}" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="10">${escapeXml(p.pin)}</text>`
        );
      }
      for (const p of b.outPins) {
        const pt = pinCoords.get(p.id);
        const active =
          activeDataVertices.has(p.id) || activeLaunchVertices.has(p.id)
            ? activeMainColor
            : activeCaptureVertices.has(p.id)
            ? "#3ee0e8"
            : "#8d97a5";
        blockParts.push(
          `<text x="${pt.x - 7}" y="${pt.y + 3.5}" text-anchor="end" fill="${active}" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="10">${escapeXml(p.pin)}</text>`
        );
      }
      blockParts.push(`</g>`);
    } else {
      // Input or Output Port Block
      blockParts.push(
        `<rect x="${b.x}" y="${b.y}" width="${b.width}" height="${b.height}" rx="2" fill="#161b24" stroke="${borderColor}" stroke-width="${borderW}" />`
      );
      blockParts.push(
        `<text x="${b.x + 8}" y="${b.y + 15}" fill="#c6cdd6" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="11.5" font-weight="700">${escapeXml(b.title)}</text>`
      );
      const subColor = b.isClockSourceOrBuf ? "#3ee0e8" : "#8d97a5";
      blockParts.push(
        `<text x="${b.x + 8}" y="${b.y + 28}" fill="${subColor}" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="9.5">${escapeXml(b.subtitle)}</text>`
      );
      const pinNode = b.kind === "input" ? b.outPins[0] : b.inPins[0];
      const pt = pinCoords.get(pinNode.id);
      const padColor =
        activeDataVertices.has(pinNode.id) || activeLaunchVertices.has(pinNode.id)
          ? activeMainColor
          : activeCaptureVertices.has(pinNode.id)
          ? "#3ee0e8"
          : "#8d97a5";
      blockParts.push(`<rect x="${pt.x - 3}" y="${pt.y - 3}" width="6" height="6" fill="${padColor}" />`);
    }

    blockParts.push("</g>");
  }

  // Ensure wire delay pills never touch gate borders or other delay pills.
  const placedBadgeRects = [];
  const blockRects = blocks.map((b) => ({
    x0: b.x - 4,
    y0: b.y - 4,
    x1: b.x + b.width + 4,
    y1: b.y + b.height + 4
  }));

  function rectsOverlap(a, c) {
    return a.x0 < c.x1 && a.x1 > c.x0 && a.y0 < c.y1 && a.y1 > c.y0;
  }

  // Place cell NLDM badges first, then wire RC badges with collision nudging if needed.
  delayBadges.sort((a, c) => (a.kind === c.kind ? 0 : a.kind === "cell" ? -1 : 1));
  for (const badge of delayBadges) {
    badge.w = Math.round(Math.max(54, badge.text.length * 6.4 + 10));
    const halfW = badge.w / 2;
    if (badge.kind === "wire") {
      const candidates = [0, -10, 14, -20, 24, -30, 34];
      for (const dy of candidates) {
        const testY = badge.y + dy;
        const box = { x0: badge.x - halfW - 2, y0: testY - 12, x1: badge.x + halfW + 2, y1: testY + 6 };
        const hitBlock = blockRects.some((br) => rectsOverlap(box, br));
        const hitBadge = placedBadgeRects.some((pr) => rectsOverlap(box, pr));
        if (!hitBlock && !hitBadge) {
          badge.y = testY;
          break;
        }
      }
    }
    placedBadgeRects.push({
      x0: badge.x - halfW - 2,
      y0: badge.y - 12,
      x1: badge.x + halfW + 2,
      y1: badge.y + 6
    });
    if (badge.y + 12 > maxBusBottom) maxBusBottom = badge.y + 12;
  }

  const svgHeight = Math.max(300, Math.round(maxBusBottom + 20));
  dom.svg.setAttribute("viewBox", `0 0 ${svgWidth} ${svgHeight}`);

  const parts = [];
  parts.push(`
    <defs>
      <marker id="arrow-dim" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="5" markerHeight="5" orient="auto-start-reverse">
        <path d="M 0 1 L 7 4 L 0 7 z" fill="#8d97a5" />
      </marker>
      <marker id="arrow-cyan" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
        <path d="M 0 1 L 7 4 L 0 7 z" fill="#3ee0e8" />
      </marker>
      <marker id="arrow-crit" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
        <path d="M 0 1 L 7 4 L 0 7 z" fill="${activeMainColor}" />
      </marker>
    </defs>
  `);

  const bannerRight = activePath
    ? `${activePath.startpoint} -> ${activePath.endpoint} | ${activePath.check_type.toUpperCase()} SLACK ${fmtPs(activePath.slack_ps, true)} ps (${activePath.status})`
    : `${resp.design} | UNCONSTRAINED`;
  parts.push(`
    <text x="16" y="21" fill="#8d97a5" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="10.5" letter-spacing="0.07em">
      CHRONOS STA DAG // ${escapeXml(resp.design.toUpperCase())} // ${resp.summary.topological_levels} LEVELS // ${resp.summary.vertex_count} PINS
    </text>
    <text x="${svgWidth - 16}" y="21" text-anchor="end" fill="${activeMainColor}" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="11" font-weight="700">
      ${escapeXml(bannerRight)}
    </text>
  `);

  parts.push(bgWires.join(""));
  parts.push(captureWires.join(""));
  parts.push(activeWires.join(""));
  parts.push(blockParts.join(""));

  // Render crisp delay callout pills on top of wires.
  for (const b of delayBadges) {
    parts.push(
      `<g pointer-events="none">
        <rect x="${Math.round(b.x - b.w / 2)}" y="${b.y - 10}" width="${b.w}" height="14" rx="1" fill="#0b0e13" stroke="${b.color}" stroke-width="0.9" />
        <text x="${b.x}" y="${b.y}" text-anchor="middle" fill="${b.color}" font-family="ui-monospace, SFMono-Regular, Menlo, monospace" font-size="9.5" font-weight="700">${escapeXml(b.text)}</text>
      </g>`
    );
  }

  dom.svg.innerHTML = parts.join("");

  // Attach click handlers for block inspection & path selection.
  for (const g of dom.svg.querySelectorAll(".svg-node-group")) {
    g.addEventListener("click", () => {
      const key = g.getAttribute("data-block-key");
      state.selectedBlockKey = key;
      const blk = blockByKey.get(key);
      if (!blk) return;

      const pinDetails = blk.allNodes
        .map((n) => {
          const arr = n.arrival_max_ps !== null ? `arr ${fmtPs(n.arrival_max_ps)}ps` : "unreached";
          const slw = n.slew_max_ps !== null ? `, slew ${fmtPs(n.slew_max_ps)}ps` : "";
          const slk = n.worst_slack_ps !== null ? `, slack ${fmtPs(n.worst_slack_ps, true)}ps` : "";
          return `${n.label} (${arr}${slw}${slk})`;
        })
        .join(" | ");
      dom.inspectorText.textContent = `${blk.title} [${blk.subtitle}]: ${pinDetails}`;
      dom.inspectorRight.textContent = `level ${Math.min(...blk.allNodes.map((n) => n.level))}..${Math.max(...blk.allNodes.map((n) => n.level))}`;

      // If an endpoint path ends inside this block, switch to its worst path!
      const matchingPathIdx = resp.paths.findIndex((p) =>
        blk.allNodes.some((n) => n.label === p.endpoint)
      );
      if (matchingPathIdx >= 0 && matchingPathIdx !== state.selectedPathIndex) {
        state.selectedPathIndex = matchingPathIdx;
        renderEndpoints(resp);
        renderPathTables(resp);
      }
      renderTimingGraphSvg(resp);
    });
  }
}

function switchTab(nextTab) {
  flushEditorToState();
  state.activeTab = nextTab;
  for (const btn of dom.tabBtns) {
    const active = btn.dataset.tab === nextTab;
    btn.classList.toggle("active", active);
    btn.setAttribute("aria-selected", active ? "true" : "false");
  }
  syncEditorFromState();
}

function escapeHtml(s) {
  return String(s)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function escapeXml(s) {
  return escapeHtml(s).replace(/'/g, "&apos;");
}

function setupEvents() {
  for (const btn of dom.presetGrid.querySelectorAll(".preset-btn")) {
    btn.addEventListener("click", () => {
      loadPreset(btn.dataset.preset);
    });
  }

  const onClockSweep = (rawVal) => {
    const val = parseFloat(rawVal);
    if (!Number.isFinite(val) || val <= 0) return;
    state.clockPs = val;
    dom.clockNumber.value = String(val);
    dom.clockSlider.value = String(Math.min(260, Math.max(20, val)));
    updateFreqReadout(val);

    // Keep SDC create_clock -period synchronized with live sweep.
    if (state.activeTab === "sdc") flushEditorToState();
    state.buffers.sdc = rewriteSdcClockPeriod(state.buffers.sdc, val);
    if (state.activeTab === "sdc") dom.sourceEditor.value = state.buffers.sdc;

    requestAnalysis(val);
  };

  dom.clockSlider.addEventListener("input", (e) => onClockSweep(e.target.value));
  dom.clockNumber.addEventListener("input", (e) => onClockSweep(e.target.value));

  dom.resetPresetBtn.addEventListener("click", () => {
    loadPreset(state.presetKey);
  });

  for (const btn of dom.tabBtns) {
    btn.addEventListener("click", () => {
      switchTab(btn.dataset.tab);
    });
  }

  dom.reanalyzeBtn.addEventListener("click", () => {
    flushEditorToState();
    // Pass null override so manual SDC edits to create_clock -period take authority.
    requestAnalysis(null);
  });

  dom.sourceEditor.addEventListener("keydown", (e) => {
    if ((e.metaKey || e.ctrlKey) && e.key === "Enter") {
      e.preventDefault();
      flushEditorToState();
      requestAnalysis(null);
    }
  });

  dom.copyJsonBtn.addEventListener("click", async () => {
    if (!state.lastResponse) return;
    try {
      await navigator.clipboard.writeText(JSON.stringify(state.lastResponse, null, 2));
      const orig = dom.copyJsonBtn.textContent;
      dom.copyJsonBtn.textContent = "Copied JSON";
      setTimeout(() => {
        dom.copyJsonBtn.textContent = orig;
      }, 1200);
    } catch (_) {
      // Clipboard blocked in non-secure context; ignore quietly.
    }
  });
}

document.addEventListener("DOMContentLoaded", () => {
  bindDom();
  setupEvents();
  loadPreset("rc_pipeline");
  initWorker();
});
