# Work Log

Chronological record of merged pull requests and closed issues, maintained by the Guide role.

<!-- Maintained automatically by the Guide triage agent. Manual edits are fine but may be overwritten. -->

## Archives

_None yet._

## Entries

### 2026-12-21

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
