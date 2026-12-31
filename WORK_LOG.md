# Work Log

Chronological record of merged pull requests and closed issues, maintained by the Guide role.

<!-- Maintained automatically by the Guide triage agent. Manual edits are fine but may be overwritten. -->

## Archives

_None yet._

## Entries

### 2026-12-31

- **Issue #309** (closed): Read -edges, -edge_shift and -duty_cycle on create_generated_clock
- **PR #312**: Support edge lists, edge shifts and duty cycles on generated clocks
- **Issue #272** (closed): Declare timing_sense names once, beside TimingSense
- **PR #325**: Declare Liberty timing_sense names once, beside TimingSense
- **Issue #244** (closed): Share the sequential characterizer’s resting-state enumeration
- **PR #324**: Share the sequential characterizer's resting-state enumeration
- **Issue #271** (closed): Declare wire model names once, beside WireModel
- **PR #323**: Declare wire model names beside their variants
- **Issue #247** (closed): Share the Liberty table and arc readers copied across chronos-char tests
- **PR #322**: Share Liberty table and arc readers across chronos-char tests
- **Issue #281** (closed): Move each relinked netlist into the timing graph without cloning it
- **PR #321**: Move relinked netlists into the corner graph
- **Issue #242** (closed): Compute per-wire routing guidance in one sink pass
- **PR #320**: Compute routing guidance in one pass over each wire’s sinks
- **Issue #240** (closed): Reuse STA's capture-edge and analysis rules in macro-model extraction
- **PR #318**: Reuse STA's capture-edge and analysis rules in macro-model extraction
- **Issue #313** (closed): Collect per-check slack rows only for corner analysis
- **PR #317**: Collect per-check slack rows only for corner analysis
- **Issue #298** (closed): Remove Cursor::rewind_to by scanning Liberty bus ranges on a local cursor copy
- **PR #319**: Scan Liberty bus ranges on a cloned cursor
- **Issue #286** (closed): Reuse one timing-constraint copy while generated clocks settle
- **PR #316**: Reuse one timing-constraint copy while generated clocks settle
- **Issue #246** (closed): Declare Liberty timing_type names beside their enum variants
- **PR #314**: Declare Liberty timing_type names beside their enum variants
- **Issue #248** (closed): Share the oracle agreement assertion and live-oracle skip across chronos-harness tests
- **PR #315**: Share the oracle agreement assertion and live-oracle skip in chronos-harness tests
- **Issue #310** (closed): Apply set_timing_derate to library cells named with get_lib_cells
- **PR #311**: Apply timing derates to qualified Liberty cells
- **Issue #307** (closed): Bring ROADMAP.md up to date with the SKY130 probe results, the routed probe and the work merged since 2026-12-21
- **PR #308**: docs: refresh roadmap with SKY130 results and timing capabilities
- **Issue #304** (closed): Read the edge-specific forms of set_clock_uncertainty (-rise_from/-fall_from/-rise_to/-fall_to)
- **PR #305**: Read the edge-qualified forms of set_clock_uncertainty
- **Issue #303** (closed): Characterize min_pulse_width for flip-flop clocks and latch enables in chronos-char
- **PR #306**: Characterize minimum pulse widths for flip-flop clocks and latch enables

### 2026-12-30

- **PR #302**: docs: Guide document maintenance update
- **Issue #159** (closed): Remove the detailed STA API that lost its only caller (analyze_detailed)
- **PR #301**: Return the linked netlist and constraints from the harness fixture loader
- **Issue #165** (closed): Return the linked netlist and constraints from the harness fixture loader
- **PR #300**: Drop the graph fields chronos-wasm emits that the workbench never reads
- **Issue #177** (closed): Remove the graph fields chronos-wasm emits that the workbench never reads
- **PR #299**: docs: Guide document maintenance update
- **PR #296**: Support edge-specific I/O delays with multiple clock references
- **Issue #294** (closed): Support -rise, -fall, -clock_fall and -add_delay on set_input_delay and set_output_delay

### 2026-12-29

- **PR #297**: Support multi-corner timing and electrical guidance in chronos guidance
- **PR #293**: Measure clear and preset energy across sequential states
- **PR #282**: Add request-driven multi-corner characterization to chronos-char
- **PR #292**: Read set_timing_derate on named cells and nets, and -cell_check
- **PR #291**: Read the SDC files that OpenSTA and OpenROAD write with write_sdc
- **PR #280**: Time several corners from chronos report, on several threads
- **PR #284**: Characterize tri-state buffers and inverters
- **PR #283**: Check clock gating setup and hold, and read set_clock_gating_check
- **PR #285**: Time three-state control arcs and non-sequential setup and hold checks
- **PR #273**: Read set_driving_cell in SDC and compute input transitions from the driving cell
- **PR #274**: Compare chronos-char with the published SKY130 HD Liberty
- **PR #270**: feat: check SDC electrical limits and weighted fanout in guidance
- **PR #202**: feat(sta): time one netlist at several corners over one timing graph
- **PR #266**: feat(netlist): flatten hierarchical multi-module netlists with OpenSTA differential tests
- **PR #265**: feat(char): measure flip-flop output energy of clear and preset assertions
- **PR #259**: Read set_case_analysis in SDC and propagate constants through STA
- **PR #262**: chronos-char: passive data, clear, preset and enable input energy on latches
- **PR #260**: feat(cli): time a design with chronos report, guidance and sdf
- **PR #245**: feat(sdc): read create_generated_clock and time divided clocks
- **Issue #295** (closed): Support multi-corner timing and electrical guidance in chronos guidance (--corner, --corner-spef, --threads)
- **Issue #289** (closed): Measure the clear and preset energy the characterizer still leaves out
- **Issue #279** (closed): Add a chronos-char command that characterizes a set of cells from one request file
- **Issue #288** (closed): Read set_timing_derate on named cells and nets, and -cell_check
- **Issue #287** (closed): Read the SDC files that OpenSTA and OpenROAD write with write_sdc
- **Issue #290** (closed): Characterize latch output-switching internal_power on asynchronous clear and preset assertions
- **Issue #278** (closed): Run several corners from the chronos command, with one thread per corner
- **Issue #277** (closed): Characterize tri-state buffers and inverters
- **Issue #275** (closed): Check clock gating setup and hold, and read set_clock_gating_check
- **Issue #276** (closed): Time three-state enable and disable arcs, and the non-sequential setup and hold checks
- **Issue #267** (closed): Read set_driving_cell in SDC and compute input transitions from the driving cell
- **Issue #252** (closed): Characterize a few SKY130 cells and compare them with the published Liberty
- **Issue #268** (closed): Read set_max_transition, set_max_capacitance and set_max_fanout in SDC and check them
- **Issue #196** (closed): Run all corners in one timing analysis over a shared graph
- **Issue #264** (closed): Flatten hierarchical multi-module structural Verilog netlists in chronos::netlist::link with OpenSTA differential verification
- **Issue #263** (closed): Measure output-pin switching power arcs from asynchronous reset and set assertions on flip-flops
- **Issue #255** (closed): Read set_case_analysis in SDC and propagate constant pin/port values through STA
- **Issue #256** (closed): Characterize passive data, clear and preset pin internal energy on latches in chronos-char
- **Issue #249** (closed): Add a `chronos` command that times a design and prints the JSON report
- **Issue #231** (closed): Read create_generated_clock and time paths of a divided clock
- **PR #258**: feat(sdc): read set_clock_groups and uncertainty between two clocks
- **Issue #251** (closed): Read `set_clock_groups` and uncertainty between two clocks

### 2026-12-28

- **PR #254**: feat(sta): slack histograms and per-stage critical-path breakdowns in JSON
- **PR #257**: feat(harness): compare the routed SKY130 probe block with OpenSTA using extracted wires
- **PR #243**: feat(sdc,sta): read set_timing_derate and apply it in the analysis
- **PR #241**: fix(sta): ideal clock transition and per-edge pin capacitance (SKY130 probe differences)
- **PR #237**: feat(sdc): read set_disable_timing and remove the disabled arcs from the analysis
- **PR #238**: feat(char): characterize flip-flop energy of data, clear and preset edges
- **PR #225**: feat(sta): time paths between clocks of two periods
- **PR #224**: feat(char): characterize the leakage and internal power of latches
- **PR #239**: refactor(char): run every ngspice deck through one checked runner
- **PR #236**: feat(sta): check minimum pulse width and minimum period, compared with OpenSTA
- **PR #235**: refactor(char): share Liberty skeleton validation across planners
- **PR #227**: feat(netlist): read constants, continuous assignments and every port bit
- **PR #234**: Fix the live OpenSTA test of the reset macro model: link the declared parent module
- **PR #223**: feat(sta): give the clock reconvergence pessimism back to checks between registers
- **PR #222**: liberty: read the constructs of the SKY130 HD library
- **PR #221**: feat(harness): time a SKY130 HD block against OpenSTA with an opt-in probe
- **PR #212**: test(char): share the ngspice probe and stdin runner across the live targets
- **PR #209**: feat(char): characterize registers with both a clear and a preset, and latches with either
- **PR #210**: refactor(sta): share the latch data-arc classification between graph and STA
- **PR #205**: feat(sta): time the wire behind the fitted driver with the ramp model
- **PR #207**: refactor(char): share the flip-flop and latch delay-table sweep
- **PR #201**: ci: run the ngspice comparisons against a pinned ngspice
- **PR #206**: feat(timing_model): extract registers with a clear or preset pin
- **PR #203**: refactor(sta): store SDF arc pin pairs together with their graph edges
- **PR #204**: refactor(sta): fill the net-indexed parasitics while annotating SPEF
- **PR #191**: feat(char): characterize the leakage and clock energy of flip-flops
- **PR #190**: feat(sdc,sta): read set_clock_latency and set_clock_uncertainty and apply them
- **PR #193**: feat(char): characterize the delay from a clear or preset pin to the outputs
- **PR #192**: feat(sta): time paths through a transparent latch, with time borrowing
- **PR #187**: refactor(char): share the latch and flip-flop setup and hold sweep
- **PR #186**: refactor(harness): share the ngspice deck runner in the rc_pipeline tests
- **Issue #250** (closed): Report slack histograms and per-stage critical-path breakdowns in JSON
- **Issue #253** (closed): Time the SKY130 probe block with extracted wires and compare with OpenSTA
- **Issue #214** (closed): Read set_timing_derate and apply it in the analysis
- **Issue #220** (closed): Explain the systematic slack differences between chronos and OpenSTA on the SKY130 block
- **Issue #232** (closed): Read set_disable_timing and remove the disabled arcs from the analysis
- **Issue #233** (closed): Characterize flip-flop energy from data, clear and preset pin transitions
- **Issue #215** (closed): Time paths between clocks of different periods
- **Issue #217** (closed): Characterize the leakage and internal power of latches
- **Issue #228** (closed): Use one checked ngspice runner for listing and measurement decks
- **Issue #230** (closed): Check minimum pulse width and minimum period, and compare with OpenSTA
- **Issue #226** (closed): Share Liberty skeleton validation across characterizer planners
- **Issue #219** (closed): Read constant connections, continuous assignments and unconnected port bits in structural Verilog
- **Issue #229** (closed): Fix the live OpenSTA test of the reset macro model: it links a module that does not exist
- **Issue #213** (closed): Give back clock reconvergence pessimism on register-to-register checks
- **Issue #218** (closed): Read the Liberty constructs of the SKY130 HD library
- **Issue #216** (closed): Time a real SKY130 block and compare it with OpenSTA
- **Issue #211** (closed): Share the ngspice probe and stdin runner in characterizer tests
- **Issue #199** (closed): Characterize registers with both a clear and a preset, and latches with either
- **Issue #208** (closed): Share the latch data-arc classification between graph ordering and STA
- **Issue #197** (closed): Time the wire behind the fitted driver with the ramp-driven wire model, then weigh the default again
- **Issue #194** (closed): Share the sequential clock and enable delay-table sweep
- **Issue #200** (closed): Run the ngspice comparisons in CI with a pinned ngspice
- **Issue #198** (closed): Let the block timing model include registers with a clear or preset pin
- **Issue #189** (closed): Store SDF arc pin pairs and their graph edges together
- **Issue #195** (closed): Remove SPEF capacitance and pi-model staging vectors
- **Issue #182** (closed): Characterize the leakage and clock energy of flip-flops
- **Issue #183** (closed): Read set_clock_uncertainty and set_clock_latency and apply them in the timing checks
- **Issue #188** (closed): Characterize the delay from a flip-flop's clear or preset pin to its outputs
- **Issue #184** (closed): Time paths through a transparent latch, with time borrowing
- **Issue #181** (closed): Share the latch and flip-flop setup and hold table sweep
- **Issue #185** (closed): Share the ngspice deck runner in the rc_pipeline tests

### 2026-12-27

- **PR #180**: feat(sta): drive the effective capacitance with the cell's own transition
- **PR #178**: feat(char): write leakage and internal power of combinational cells
- **PR #179**: feat(sta): time propagation through clear and preset arcs
- **PR #176**: feat(char): characterize latches
- **Issue #171** (closed): Drive the effective-capacitance model with the cell's own transition, then choose the default wire model
- **Issue #174** (closed): Characterize leakage and internal power
- **Issue #172** (closed): Analyze propagation through clear and preset arcs
- **Issue #173** (closed): Characterize latches
- **PR #170**: Bump Repo Skills 0.29.29 -> 0.31.2
- **PR #169**: refactor(spef): share one tree between Elmore delays and the pi model
- **PR #168**: refactor(harness): check the SPEF oracle deltas through one recorded row
- **PR #163**: feat(sta): load a driver with an effective capacitance behind a resistive net
- **PR #164**: feat(char): characterize recovery and removal of a clear or preset pin
- **Issue #167** (closed): Reuse one SPEF tree for effective-capacitance annotation
- **Issue #166** (closed): Use one endpoint delta check in the SPEF oracle tests
- **Issue #161** (closed): Compute an effective capacitance for a driver behind an RC net and compare it with OpenSTA
- **Issue #162** (closed): Characterize recovery and removal times of flip-flops with an asynchronous reset

### 2026-12-26

- **PR #158**: refactor(wasm): drop the power summary the workbench no longer reads
- **PR #153**: feat(char): characterize flip-flops with bisection setup and hold
- **PR #157**: refactor(sta): match -through stages from the precomputed table alone
- **PR #155**: refactor(timing_model): reuse the block's timing graph in the reference analysis
- **PR #156**: refactor(spef): build the SPEF load-delay map once per annotated net
- **PR #150**: feat(sta): per-pin slack and deterministic per-net timing guidance JSON
- **PR #151**: feat(timing_model): emit black-box Liberty timing models of a block
- **PR #146**: feat(sta): apply SDC maximum and minimum path delays
- **PR #145**: feat: characterize combinational cells into Liberty with ngspice
- **Issue #119** (closed): Remove the power summary the WASM runner computes but the workbench no longer reads
- **Issue #117** (closed): Characterize flip-flops: clock-to-output tables and setup and hold times found by bisection
- **Issue #147** (closed): Use precomputed through-stage matches during timing propagation
- **Issue #154** (closed): Reuse the timing graph in macro-model reference analysis
- **Issue #152** (closed): Remove the second delay map from SPEF annotation
- **Issue #148** (closed): Export deterministic per-net timing criticality and pin slew/capacitance margin JSON for timing-driven P&R
- **Issue #149** (closed): Emit hierarchical black-box Liberty (.lib) timing models from a timed gate-level sub-block and SPEF
- **Issue #112** (closed): Evaluate set_max_delay and set_min_delay during STA
- **Issue #116** (closed): Characterize combinational cells from SPICE into a Liberty file with NLDM delay and slew tables

### 2026-12-25

- **PR #144**: chore: remove unused fmtNum helper and placeholder skeleton_builds test
- **PR #142**: feat: model a wire's response to its driver's ramp
- **PR #140**: refactor(wasm): stage each report path once
- **Issue #143** (closed): Remove the unused fmtNum helper in the workbench and the placeholder skeleton_builds test
- **Issue #114** (closed): Model a wire's response to its driver's ramp in the two-moment wire model
- **Issue #133** (closed): Stage the critical path once in chronos-wasm instead of enriching it again for the summary
- **PR #138**: refactor(sta): build the timing graph inside the analysis
- **PR #136**: refactor(harness): build a fixture's OpenSTA run in one place
- **Issue #95** (closed): Remove the graph argument of sta::analyze, which the analysis rebuilds on every call to check it
- **Issue #118** (closed): Build a fixture's OpenSTA run in one place instead of repeating the StaRun chain at each caller
- **PR #137**: refactor(netlist): name a report pin in one place with Netlist::report_name
- **PR #135**: refactor(harness): look a fixture up by name in chronos_harness::fixtures
- **PR #132**: refactor(wasm): drop the ===TOP=== request section the workbench sends empty
- **Issue #130** (closed): Name a report pin in one place instead of copying sta::pin_name into chronos-wasm
- **Issue #134** (closed): Look a fixture up by name in chronos_harness::fixtures instead of repeating the search and error at each example
- **Issue #124** (closed): Remove the ===TOP=== request section of chronos-wasm, which the workbench only ever sends empty
- **PR #126**: Build the two-moment load delays in one place in spef
- **PR #129**: Validate chronos-wasm test JSON with a serde_json dev-dependency
- **PR #128**: Remove the SDC copy of the net-load calculation
- **PR #127**: Load the workbench presets and cell library from fixtures/
- **PR #125**: Share the source-position helpers of the parser tests
- **PR #121**: Bound the arrivals a vertex keeps under an analysis
- **Issue #123** (closed): Build the two-moment load delays in one place in chronos::spef
- **Issue #105** (closed): Replace the hand-written JSON validator in chronos-wasm tests with a serde_json dev-dependency
- **Issue #89** (closed): Remove sdc::Constraints::lumped_load, a second net-load calculation the analysis does not use
- **Issue #122** (closed): Load the workbench sample circuits from fixtures/ instead of keeping copies in workbench.js
- **Issue #120** (closed): Share the source-position helpers of the chronos parser tests in one tests/common module
- **Issue #113** (closed): Bound the arrivals a vertex keeps when timing exceptions multiply path states

### 2026-12-24

- **PR #111**: refactor(harness): share one fixture load-and-analyse helper
- **PR #108**: Apply set_false_path and set_multicycle_path during STA
- **PR #109**: feat(sta): propagate two-moment wire delay and slew through STA
- **PR #107**: feat(sta): time recovery and removal checks
- **PR #106**: Write SDF 3.0 from a timing analysis
- **Issue #110** (closed): Share one fixture load-and-analyse helper across the chronos-harness examples and tests
- **Issue #102** (closed): Apply set_false_path and set_multicycle_path during STA
- **Issue #103** (closed): Propagate two-moment wire delay and slew through STA
- **Issue #101** (closed): Time recovery and removal checks in STA
- **Issue #104** (closed): Write SDF from a timing analysis

### 2026-12-22

- **PR #99**: refactor(sdc): match command flags where they are handled
- **PR #97**: fix(sta): reject negative lumped capacitance contributions
- **PR #92**: feat(sta): take net load and Elmore wire delay from SPEF parasitics
- **PR #93**: feat: estimate RC tree delay and slew from two moments
- **Issue #98** (closed): Remove the SDC reader’s duplicate flag tables
- **Issue #96** (closed): sta: the lumped model accepts a negative pin load and reports a negative load, delay and slew
- **Issue #90** (closed): Use SPEF parasitics in STA: net load and Elmore wire delay
- **Issue #91** (closed): Compute RC tree delay and slew from two moments in chronos::spef
- **PR #86**: refactor: share source position calculations across Liberty and SDC
- **PR #85**: feat: build STA constraints from parsed SDC
- **PR #82**: fix: run raw OpenSTA captures through the adapter's launcher
- **PR #74**: Bump Repo Skills 0.29.20 -> 0.29.29
- **Issue #83** (closed): Compute source positions from byte offsets with one shared Pos helper
- **Issue #84** (closed): Build STA constraints from a parsed SDC file
- **Issue #81** (closed): Share OpenSTA process setup between raw and JSON fixture reports

### 2026-12-21

- **PR #79**: docs: describe register-to-register STA in README and crate overview
- **PR #77**: docs: write the roadmap
- **PR #75**: fix: refuse a setup or hold check whose clock pin no clock reaches
- **PR #71**: feat: resolve Liberty bus and bundle members in pin functions
- **PR #73**: test: compare chronos::sta directly with the OpenSTA oracle
- **PR #72**: fix: capture setup with the earliest clock and hold with the latest
- **PR #67**: feat: add clock-to-Q, propagated clocks and setup/hold checks to sta
- **Issue #78** (closed): Document register-to-register STA in the README and crate overview
- **Issue #69** (closed): sta: a register no clock reaches is dropped from the report without a diagnostic
- **Issue #66** (closed): liberty: resolve bus and bundle pin names in function expressions
- **Issue #40** (closed): Add static arrival, slew, required-time, and setup/hold slack propagation over TimingGraph
- **Issue #44** (closed): sta: OpenSTA differential tests for chronos::sta on the three fixtures
- **Issue #68** (closed): sta: setup and hold read the capture clock from their own analysis, not the pessimistic one
- **Issue #43** (closed): sta: clock-to-Q, propagated clocks, setup/hold checks for reg_to_reg
- **PR #65**: feat: read Liberty pin functions and ff/latch groups into the model
- **PR #63**: perf: deduplicate STA net loads in one pass
- **Issue #59** (closed): liberty: read pin function and ff / latch groups into a typed boolean-expression model
- **Issue #50** (closed): sta: lump high-fanout net loads without the quadratic dedup scan

### 2026-12-20

- **PR #48**: feat: add combinational STA with constraints, slews and slack
- **Issue #42** (closed): sta: constraints, net capacitance, forward slew/arrival and slack for combinational fixtures
- **PR #61**: feat: read Liberty leakage and internal power groups
- **Issue #60** (closed): liberty: read leakage_power and internal_power groups with power_lut_template tables
- **PR #57**: feat: parse SDC timing exceptions with get_pins and get_cells queries
- **PR #55**: fix: skip unsupported SPEF sections and record their spans
- **Issue #56** (closed): sdc: parse and model set_false_path, set_multicycle_path, and set_max_delay timing exceptions
- **Issue #52** (closed): SPEF reader rejects files containing non-`*D_NET` top-level sections
- **PR #51**: feat: read SPEF parasitics and compute Elmore tree delays
- **Issue #41** (closed): Add IEEE 1481 SPEF parasitic RC net reader and Elmore tree delay calculator

### 2026-12-19

- **PR #47**: refactor: drop the fan-in scan from timing graph levelization
- **PR #46**: feat: add SDC reader for clocks, I/O delays, slews and loads
- **Issue #45** (closed): Remove the extra fan-in scan from timing graph levelization
- **Issue #39** (closed): Add SDC timing constraint model and reader for clocks, I/O delays, slews, and loads
- **PR #37**: test: retry a busy stand-in executable in the OpenSTA harness tests
- **Issue #35** (closed): test flake: a_stand_in_uses_caller_relative_paths_and_reports_diagnostics_from_both_streams fails on test (ubuntu-24.04) with ETXTBSY
- **PR #34**: refactor: compare positional report lists through one helper
- **Issue #33** (closed): Share ordered-list traversal in the timing-report comparator
- **PR #32**: refactor: share one byte cursor across the Liberty and netlist lexers
- **Issue #30** (closed): Share one lexer cursor between the Liberty and netlist lexers
- **PR #29**: feat: add timing graph with levelization and loop detection
- **Issue #25** (closed): Timing graph: construction, levelization and combinational loop detection from a linked netlist
- **PR #27**: feat: add structural Verilog netlist reader and Liberty link step
- **Issue #24** (closed): Structural Verilog netlist reader and link against the Liberty library model

### 2026-12-17

- **PR #20**: feat: add typed Liberty library model with units and NLDM timing arcs
- **PR #14**: fix: harden licence gate exemptions and fail closed on diff errors
- **Issue #3** (closed): Liberty (.lib) front end: lossless group parser, unit normalization, and NLDM 1D/2D interpolation
- **Issue #6** (closed): Liberty front end: unit normalization and cell/pin/timing-arc model with NLDM tables
- **Issue #11** (closed): Licence gate hardening: spec-route fails open on a git diff error, and three exemption gaps

### 2026-12-16

- **PR #18**: Bump Repo Skills 0.29.15 -> 0.29.20
- **PR #17**: fix: parse OpenSTA clock periods, touching fields, Error-named clocks
- **PR #15**: feat: add differential STA oracle harness and timing fixtures
- **Issue #16** (closed): OpenSTA adapter: generated-clock period, 20 ns waveform parsing, and clock names starting with Error
- **Issue #2** (closed): Differential STA oracle harness and gate-level Verilog + Liberty + SDC fixture corpus

### 2026-12-15

- **PR #12**: fix: keep NLDM bracketing exact on segments wider than f64
- **PR #10**: feat: add Liberty tokenizer and lossless group AST with spans
- **PR #8**: feat: add NLDM 1D/2D table evaluator with linear extrapolation
- **PR #7**: feat: add licence gate: cargo-deny, copyleft scan, spec-route check
- **Issue #9** (closed): nldm: overflowing axis segment width breaks interpolation and grid-point lookups
- **Issue #5** (closed): NLDM 1D/2D table evaluator: bilinear interpolation and linear extrapolation
- **Issue #4** (closed): Liberty front end: tokenizer and lossless group AST with span diagnostics
- **Issue #1** (closed): Licence gate: cargo-deny, copyleft-notice scan, and spec-route PR path check


- **Issue #159** (closed): Remove the detailed STA API that lost its only caller (analyze_detailed)
- **PR #301**: Return the linked netlist and constraints from the harness fixture loader
- **Issue #165** (closed): Return the linked netlist and constraints from the harness fixture loader
- **PR #300**: Drop the graph fields chronos-wasm emits that the workbench never reads
- **Issue #177** (closed): Remove the graph fields chronos-wasm emits that the workbench never reads
- **PR #299**: docs: Guide document maintenance update
- **PR #296**: Support edge-specific I/O delays with multiple clock references
- **Issue #294** (closed): Support -rise, -fall, -clock_fall and -add_delay on set_input_delay and set_output_delay

### 2026-12-29

- **PR #297**: Support multi-corner timing and electrical guidance in chronos guidance
- **PR #293**: Measure clear and preset energy across sequential states
- **PR #282**: Add request-driven multi-corner characterization to chronos-char
- **PR #292**: Read set_timing_derate on named cells and nets, and -cell_check
- **PR #291**: Read the SDC files that OpenSTA and OpenROAD write with write_sdc
- **PR #280**: Time several corners from chronos report, on several threads
- **PR #284**: Characterize tri-state buffers and inverters
- **PR #283**: Check clock gating setup and hold, and read set_clock_gating_check
- **PR #285**: Time three-state control arcs and non-sequential setup and hold checks
- **PR #273**: Read set_driving_cell in SDC and compute input transitions from the driving cell
- **PR #274**: Compare chronos-char with the published SKY130 HD Liberty
- **PR #270**: feat: check SDC electrical limits and weighted fanout in guidance
- **PR #202**: feat(sta): time one netlist at several corners over one timing graph
- **PR #266**: feat(netlist): flatten hierarchical multi-module netlists with OpenSTA differential tests
- **PR #265**: feat(char): measure flip-flop output energy of clear and preset assertions
- **PR #259**: Read set_case_analysis in SDC and propagate constants through STA
- **PR #262**: chronos-char: passive data, clear, preset and enable input energy on latches
- **PR #260**: feat(cli): time a design with chronos report, guidance and sdf
- **PR #245**: feat(sdc): read create_generated_clock and time divided clocks
- **Issue #295** (closed): Support multi-corner timing and electrical guidance in chronos guidance (--corner, --corner-spef, --threads)
- **Issue #289** (closed): Measure the clear and preset energy the characterizer still leaves out
- **Issue #279** (closed): Add a chronos-char command that characterizes a set of cells from one request file
- **Issue #288** (closed): Read set_timing_derate on named cells and nets, and -cell_check
- **Issue #287** (closed): Read the SDC files that OpenSTA and OpenROAD write with write_sdc
- **Issue #290** (closed): Characterize latch output-switching internal_power on asynchronous clear and preset assertions
- **Issue #278** (closed): Run several corners from the chronos command, with one thread per corner
- **Issue #277** (closed): Characterize tri-state buffers and inverters
- **Issue #275** (closed): Check clock gating setup and hold, and read set_clock_gating_check
- **Issue #276** (closed): Time three-state enable and disable arcs, and the non-sequential setup and hold checks
- **Issue #267** (closed): Read set_driving_cell in SDC and compute input transitions from the driving cell
- **Issue #252** (closed): Characterize a few SKY130 cells and compare them with the published Liberty
- **Issue #268** (closed): Read set_max_transition, set_max_capacitance and set_max_fanout in SDC and check them
- **Issue #196** (closed): Run all corners in one timing analysis over a shared graph
- **Issue #264** (closed): Flatten hierarchical multi-module structural Verilog netlists in chronos::netlist::link with OpenSTA differential verification
- **Issue #263** (closed): Measure output-pin switching power arcs from asynchronous reset and set assertions on flip-flops
- **Issue #255** (closed): Read set_case_analysis in SDC and propagate constant pin/port values through STA
- **Issue #256** (closed): Characterize passive data, clear and preset pin internal energy on latches in chronos-char
- **Issue #249** (closed): Add a `chronos` command that times a design and prints the JSON report
- **Issue #231** (closed): Read create_generated_clock and time paths of a divided clock
- **PR #258**: feat(sdc): read set_clock_groups and uncertainty between two clocks
- **Issue #251** (closed): Read `set_clock_groups` and uncertainty between two clocks

### 2026-12-28

- **PR #254**: feat(sta): slack histograms and per-stage critical-path breakdowns in JSON
- **PR #257**: feat(harness): compare the routed SKY130 probe block with OpenSTA using extracted wires
- **PR #243**: feat(sdc,sta): read set_timing_derate and apply it in the analysis
- **PR #241**: fix(sta): ideal clock transition and per-edge pin capacitance (SKY130 probe differences)
- **PR #237**: feat(sdc): read set_disable_timing and remove the disabled arcs from the analysis
- **PR #238**: feat(char): characterize flip-flop energy of data, clear and preset edges
- **PR #225**: feat(sta): time paths between clocks of two periods
- **PR #224**: feat(char): characterize the leakage and internal power of latches
- **PR #239**: refactor(char): run every ngspice deck through one checked runner
- **PR #236**: feat(sta): check minimum pulse width and minimum period, compared with OpenSTA
- **PR #235**: refactor(char): share Liberty skeleton validation across planners
- **PR #227**: feat(netlist): read constants, continuous assignments and every port bit
- **PR #234**: Fix the live OpenSTA test of the reset macro model: link the declared parent module
- **PR #223**: feat(sta): give the clock reconvergence pessimism back to checks between registers
- **PR #222**: liberty: read the constructs of the SKY130 HD library
- **PR #221**: feat(harness): time a SKY130 HD block against OpenSTA with an opt-in probe
- **PR #212**: test(char): share the ngspice probe and stdin runner across the live targets
- **PR #209**: feat(char): characterize registers with both a clear and a preset, and latches with either
- **PR #210**: refactor(sta): share the latch data-arc classification between graph and STA
- **PR #205**: feat(sta): time the wire behind the fitted driver with the ramp model
- **PR #207**: refactor(char): share the flip-flop and latch delay-table sweep
- **PR #201**: ci: run the ngspice comparisons against a pinned ngspice
- **PR #206**: feat(timing_model): extract registers with a clear or preset pin
- **PR #203**: refactor(sta): store SDF arc pin pairs together with their graph edges
- **PR #204**: refactor(sta): fill the net-indexed parasitics while annotating SPEF
- **PR #191**: feat(char): characterize the leakage and clock energy of flip-flops
- **PR #190**: feat(sdc,sta): read set_clock_latency and set_clock_uncertainty and apply them
- **PR #193**: feat(char): characterize the delay from a clear or preset pin to the outputs
- **PR #192**: feat(sta): time paths through a transparent latch, with time borrowing
- **PR #187**: refactor(char): share the latch and flip-flop setup and hold sweep
- **PR #186**: refactor(harness): share the ngspice deck runner in the rc_pipeline tests
- **Issue #250** (closed): Report slack histograms and per-stage critical-path breakdowns in JSON
- **Issue #253** (closed): Time the SKY130 probe block with extracted wires and compare with OpenSTA
- **Issue #214** (closed): Read set_timing_derate and apply it in the analysis
- **Issue #220** (closed): Explain the systematic slack differences between chronos and OpenSTA on the SKY130 block
- **Issue #232** (closed): Read set_disable_timing and remove the disabled arcs from the analysis
- **Issue #233** (closed): Characterize flip-flop energy from data, clear and preset pin transitions
- **Issue #215** (closed): Time paths between clocks of different periods
- **Issue #217** (closed): Characterize the leakage and internal power of latches
- **Issue #228** (closed): Use one checked ngspice runner for listing and measurement decks
- **Issue #230** (closed): Check minimum pulse width and minimum period, and compare with OpenSTA
- **Issue #226** (closed): Share Liberty skeleton validation across characterizer planners
- **Issue #219** (closed): Read constant connections, continuous assignments and unconnected port bits in structural Verilog
- **Issue #229** (closed): Fix the live OpenSTA test of the reset macro model: it links a module that does not exist
- **Issue #213** (closed): Give back clock reconvergence pessimism on register-to-register checks
- **Issue #218** (closed): Read the Liberty constructs of the SKY130 HD library
- **Issue #216** (closed): Time a real SKY130 block and compare it with OpenSTA
- **Issue #211** (closed): Share the ngspice probe and stdin runner in characterizer tests
- **Issue #199** (closed): Characterize registers with both a clear and a preset, and latches with either
- **Issue #208** (closed): Share the latch data-arc classification between graph ordering and STA
- **Issue #197** (closed): Time the wire behind the fitted driver with the ramp-driven wire model, then weigh the default again
- **Issue #194** (closed): Share the sequential clock and enable delay-table sweep
- **Issue #200** (closed): Run the ngspice comparisons in CI with a pinned ngspice
- **Issue #198** (closed): Let the block timing model include registers with a clear or preset pin
- **Issue #189** (closed): Store SDF arc pin pairs and their graph edges together
- **Issue #195** (closed): Remove SPEF capacitance and pi-model staging vectors
- **Issue #182** (closed): Characterize the leakage and clock energy of flip-flops
- **Issue #183** (closed): Read set_clock_uncertainty and set_clock_latency and apply them in the timing checks
- **Issue #188** (closed): Characterize the delay from a flip-flop's clear or preset pin to its outputs
- **Issue #184** (closed): Time paths through a transparent latch, with time borrowing
- **Issue #181** (closed): Share the latch and flip-flop setup and hold table sweep
- **Issue #185** (closed): Share the ngspice deck runner in the rc_pipeline tests

### 2026-12-27

- **PR #180**: feat(sta): drive the effective capacitance with the cell's own transition
- **PR #178**: feat(char): write leakage and internal power of combinational cells
- **PR #179**: feat(sta): time propagation through clear and preset arcs
- **PR #176**: feat(char): characterize latches
- **Issue #171** (closed): Drive the effective-capacitance model with the cell's own transition, then choose the default wire model
- **Issue #174** (closed): Characterize leakage and internal power
- **Issue #172** (closed): Analyze propagation through clear and preset arcs
- **Issue #173** (closed): Characterize latches
- **PR #170**: Bump Repo Skills 0.29.29 -> 0.31.2
- **PR #169**: refactor(spef): share one tree between Elmore delays and the pi model
- **PR #168**: refactor(harness): check the SPEF oracle deltas through one recorded row
- **PR #163**: feat(sta): load a driver with an effective capacitance behind a resistive net
- **PR #164**: feat(char): characterize recovery and removal of a clear or preset pin
- **Issue #167** (closed): Reuse one SPEF tree for effective-capacitance annotation
- **Issue #166** (closed): Use one endpoint delta check in the SPEF oracle tests
- **Issue #161** (closed): Compute an effective capacitance for a driver behind an RC net and compare it with OpenSTA
- **Issue #162** (closed): Characterize recovery and removal times of flip-flops with an asynchronous reset

### 2026-12-26

- **PR #158**: refactor(wasm): drop the power summary the workbench no longer reads
- **PR #153**: feat(char): characterize flip-flops with bisection setup and hold
- **PR #157**: refactor(sta): match -through stages from the precomputed table alone
- **PR #155**: refactor(timing_model): reuse the block's timing graph in the reference analysis
- **PR #156**: refactor(spef): build the SPEF load-delay map once per annotated net
- **PR #150**: feat(sta): per-pin slack and deterministic per-net timing guidance JSON
- **PR #151**: feat(timing_model): emit black-box Liberty timing models of a block
- **PR #146**: feat(sta): apply SDC maximum and minimum path delays
- **PR #145**: feat: characterize combinational cells into Liberty with ngspice
- **Issue #119** (closed): Remove the power summary the WASM runner computes but the workbench no longer reads
- **Issue #117** (closed): Characterize flip-flops: clock-to-output tables and setup and hold times found by bisection
- **Issue #147** (closed): Use precomputed through-stage matches during timing propagation
- **Issue #154** (closed): Reuse the timing graph in macro-model reference analysis
- **Issue #152** (closed): Remove the second delay map from SPEF annotation
- **Issue #148** (closed): Export deterministic per-net timing criticality and pin slew/capacitance margin JSON for timing-driven P&R
- **Issue #149** (closed): Emit hierarchical black-box Liberty (.lib) timing models from a timed gate-level sub-block and SPEF
- **Issue #112** (closed): Evaluate set_max_delay and set_min_delay during STA
- **Issue #116** (closed): Characterize combinational cells from SPICE into a Liberty file with NLDM delay and slew tables

### 2026-12-25

- **PR #144**: chore: remove unused fmtNum helper and placeholder skeleton_builds test
- **PR #142**: feat: model a wire's response to its driver's ramp
- **PR #140**: refactor(wasm): stage each report path once
- **Issue #143** (closed): Remove the unused fmtNum helper in the workbench and the placeholder skeleton_builds test
- **Issue #114** (closed): Model a wire's response to its driver's ramp in the two-moment wire model
- **Issue #133** (closed): Stage the critical path once in chronos-wasm instead of enriching it again for the summary
- **PR #138**: refactor(sta): build the timing graph inside the analysis
- **PR #136**: refactor(harness): build a fixture's OpenSTA run in one place
- **Issue #95** (closed): Remove the graph argument of sta::analyze, which the analysis rebuilds on every call to check it
- **Issue #118** (closed): Build a fixture's OpenSTA run in one place instead of repeating the StaRun chain at each caller
- **PR #137**: refactor(netlist): name a report pin in one place with Netlist::report_name
- **PR #135**: refactor(harness): look a fixture up by name in chronos_harness::fixtures
- **PR #132**: refactor(wasm): drop the ===TOP=== request section the workbench sends empty
- **Issue #130** (closed): Name a report pin in one place instead of copying sta::pin_name into chronos-wasm
- **Issue #134** (closed): Look a fixture up by name in chronos_harness::fixtures instead of repeating the search and error at each example
- **Issue #124** (closed): Remove the ===TOP=== request section of chronos-wasm, which the workbench only ever sends empty
- **PR #126**: Build the two-moment load delays in one place in spef
- **PR #129**: Validate chronos-wasm test JSON with a serde_json dev-dependency
- **PR #128**: Remove the SDC copy of the net-load calculation
- **PR #127**: Load the workbench presets and cell library from fixtures/
- **PR #125**: Share the source-position helpers of the parser tests
- **PR #121**: Bound the arrivals a vertex keeps under an analysis
- **Issue #123** (closed): Build the two-moment load delays in one place in chronos::spef
- **Issue #105** (closed): Replace the hand-written JSON validator in chronos-wasm tests with a serde_json dev-dependency
- **Issue #89** (closed): Remove sdc::Constraints::lumped_load, a second net-load calculation the analysis does not use
- **Issue #122** (closed): Load the workbench sample circuits from fixtures/ instead of keeping copies in workbench.js
- **Issue #120** (closed): Share the source-position helpers of the chronos parser tests in one tests/common module
- **Issue #113** (closed): Bound the arrivals a vertex keeps when timing exceptions multiply path states

### 2026-12-24

- **PR #111**: refactor(harness): share one fixture load-and-analyse helper
- **PR #108**: Apply set_false_path and set_multicycle_path during STA
- **PR #109**: feat(sta): propagate two-moment wire delay and slew through STA
- **PR #107**: feat(sta): time recovery and removal checks
- **PR #106**: Write SDF 3.0 from a timing analysis
- **Issue #110** (closed): Share one fixture load-and-analyse helper across the chronos-harness examples and tests
- **Issue #102** (closed): Apply set_false_path and set_multicycle_path during STA
- **Issue #103** (closed): Propagate two-moment wire delay and slew through STA
- **Issue #101** (closed): Time recovery and removal checks in STA
- **Issue #104** (closed): Write SDF from a timing analysis

### 2026-12-22

- **PR #99**: refactor(sdc): match command flags where they are handled
- **PR #97**: fix(sta): reject negative lumped capacitance contributions
- **PR #92**: feat(sta): take net load and Elmore wire delay from SPEF parasitics
- **PR #93**: feat: estimate RC tree delay and slew from two moments
- **Issue #98** (closed): Remove the SDC reader’s duplicate flag tables
- **Issue #96** (closed): sta: the lumped model accepts a negative pin load and reports a negative load, delay and slew
- **Issue #90** (closed): Use SPEF parasitics in STA: net load and Elmore wire delay
- **Issue #91** (closed): Compute RC tree delay and slew from two moments in chronos::spef
- **PR #86**: refactor: share source position calculations across Liberty and SDC
- **PR #85**: feat: build STA constraints from parsed SDC
- **PR #82**: fix: run raw OpenSTA captures through the adapter's launcher
- **PR #74**: Bump Repo Skills 0.29.20 -> 0.29.29
- **Issue #83** (closed): Compute source positions from byte offsets with one shared Pos helper
- **Issue #84** (closed): Build STA constraints from a parsed SDC file
- **Issue #81** (closed): Share OpenSTA process setup between raw and JSON fixture reports

### 2026-12-21

- **PR #79**: docs: describe register-to-register STA in README and crate overview
- **PR #77**: docs: write the roadmap
- **PR #75**: fix: refuse a setup or hold check whose clock pin no clock reaches
- **PR #71**: feat: resolve Liberty bus and bundle members in pin functions
- **PR #73**: test: compare chronos::sta directly with the OpenSTA oracle
- **PR #72**: fix: capture setup with the earliest clock and hold with the latest
- **PR #67**: feat: add clock-to-Q, propagated clocks and setup/hold checks to sta
- **Issue #78** (closed): Document register-to-register STA in the README and crate overview
- **Issue #69** (closed): sta: a register no clock reaches is dropped from the report without a diagnostic
- **Issue #66** (closed): liberty: resolve bus and bundle pin names in function expressions
- **Issue #40** (closed): Add static arrival, slew, required-time, and setup/hold slack propagation over TimingGraph
- **Issue #44** (closed): sta: OpenSTA differential tests for chronos::sta on the three fixtures
- **Issue #68** (closed): sta: setup and hold read the capture clock from their own analysis, not the pessimistic one
- **Issue #43** (closed): sta: clock-to-Q, propagated clocks, setup/hold checks for reg_to_reg
- **PR #65**: feat: read Liberty pin functions and ff/latch groups into the model
- **PR #63**: perf: deduplicate STA net loads in one pass
- **Issue #59** (closed): liberty: read pin function and ff / latch groups into a typed boolean-expression model
- **Issue #50** (closed): sta: lump high-fanout net loads without the quadratic dedup scan

### 2026-12-20

- **PR #48**: feat: add combinational STA with constraints, slews and slack
- **Issue #42** (closed): sta: constraints, net capacitance, forward slew/arrival and slack for combinational fixtures
- **PR #61**: feat: read Liberty leakage and internal power groups
- **Issue #60** (closed): liberty: read leakage_power and internal_power groups with power_lut_template tables
- **PR #57**: feat: parse SDC timing exceptions with get_pins and get_cells queries
- **PR #55**: fix: skip unsupported SPEF sections and record their spans
- **Issue #56** (closed): sdc: parse and model set_false_path, set_multicycle_path, and set_max_delay timing exceptions
- **Issue #52** (closed): SPEF reader rejects files containing non-`*D_NET` top-level sections
- **PR #51**: feat: read SPEF parasitics and compute Elmore tree delays
- **Issue #41** (closed): Add IEEE 1481 SPEF parasitic RC net reader and Elmore tree delay calculator

### 2026-12-19

- **PR #47**: refactor: drop the fan-in scan from timing graph levelization
- **PR #46**: feat: add SDC reader for clocks, I/O delays, slews and loads
- **Issue #45** (closed): Remove the extra fan-in scan from timing graph levelization
- **Issue #39** (closed): Add SDC timing constraint model and reader for clocks, I/O delays, slews, and loads
- **PR #37**: test: retry a busy stand-in executable in the OpenSTA harness tests
- **Issue #35** (closed): test flake: a_stand_in_uses_caller_relative_paths_and_reports_diagnostics_from_both_streams fails on test (ubuntu-24.04) with ETXTBSY
- **PR #34**: refactor: compare positional report lists through one helper
- **Issue #33** (closed): Share ordered-list traversal in the timing-report comparator
- **PR #32**: refactor: share one byte cursor across the Liberty and netlist lexers
- **Issue #30** (closed): Share one lexer cursor between the Liberty and netlist lexers
- **PR #29**: feat: add timing graph with levelization and loop detection
- **Issue #25** (closed): Timing graph: construction, levelization and combinational loop detection from a linked netlist
- **PR #27**: feat: add structural Verilog netlist reader and Liberty link step
- **Issue #24** (closed): Structural Verilog netlist reader and link against the Liberty library model

### 2026-12-17

- **PR #20**: feat: add typed Liberty library model with units and NLDM timing arcs
- **PR #14**: fix: harden licence gate exemptions and fail closed on diff errors
- **Issue #3** (closed): Liberty (.lib) front end: lossless group parser, unit normalization, and NLDM 1D/2D interpolation
- **Issue #6** (closed): Liberty front end: unit normalization and cell/pin/timing-arc model with NLDM tables
- **Issue #11** (closed): Licence gate hardening: spec-route fails open on a git diff error, and three exemption gaps

### 2026-12-16

- **PR #18**: Bump Repo Skills 0.29.15 -> 0.29.20
- **PR #17**: fix: parse OpenSTA clock periods, touching fields, Error-named clocks
- **PR #15**: feat: add differential STA oracle harness and timing fixtures
- **Issue #16** (closed): OpenSTA adapter: generated-clock period, 20 ns waveform parsing, and clock names starting with Error
- **Issue #2** (closed): Differential STA oracle harness and gate-level Verilog + Liberty + SDC fixture corpus

### 2026-12-15

- **PR #12**: fix: keep NLDM bracketing exact on segments wider than f64
- **PR #10**: feat: add Liberty tokenizer and lossless group AST with spans
- **PR #8**: feat: add NLDM 1D/2D table evaluator with linear extrapolation
- **PR #7**: feat: add licence gate: cargo-deny, copyleft scan, spec-route check
- **Issue #9** (closed): nldm: overflowing axis segment width breaks interpolation and grid-point lookups
- **Issue #5** (closed): NLDM 1D/2D table evaluator: bilinear interpolation and linear extrapolation
- **Issue #4** (closed): Liberty front end: tokenizer and lossless group AST with span diagnostics
- **Issue #1** (closed): Licence gate: cargo-deny, copyleft-notice scan, and spec-route PR path check
