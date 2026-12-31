#!/bin/sh
# Run from the repository root with OPENSTA_BIN set: captures the report and
# the export of each case.
set -eu
D=chronos-harness/tests/data/opensta
E=$D/edge_uncertainty
for f in "$E"/*.sdc; do
  ARCS=
  case=$(basename "$f" .sdc)
  case $case in
    *.export) continue ;;
    reg.*) TOP=edge_uncertainty LIB=fixtures/chronos_test_stdcells.lib VERILOG=$E/edge_uncertainty.v ;;
    io.*) TOP=io_delays LIB=fixtures/chronos_test_stdcells.lib VERILOG=$D/io_delays/io_delays.v ;;
    reset) ARCS=--preset-clear-arcs TOP=async_reset LIB=fixtures/chronos_test_stdcells.lib VERILOG=fixtures/async_reset/async_reset.v ;;
    latches) TOP=latches LIB=$D/latches/latches.lib VERILOG=$D/latches/latches.v ;;
  esac
  cargo run -q -p chronos-harness --example sta_report -- \
    --top $TOP --lib $LIB --verilog $VERILOG --sdc "$f" $ARCS --raw > "$E/$case.txt"
  CASE=$case TOP=$TOP LIB=$LIB VERILOG=$VERILOG "$OPENSTA_BIN" -no_init -exit "$E/export.tcl"
done
