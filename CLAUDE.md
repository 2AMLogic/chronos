# Working in chronos

A from-scratch MIT Rust static timing analysis (STA) engine and Liberty (`.lib`)
characterizer. Read [`README.md`](README.md) for the plan and
[`CONTRIBUTING.md`](CONTRIBUTING.md) before writing code.

## Rules for this repo

- **Licence boundary.** Never copy or translate code, comments, grammars, or
  test files from another STA or characterization tool. OpenSTA (GPL-3.0) and
  any other copyleft tool source may be opened **only** on a `Spec:` issue by a
  reading session that writes prose/math behavioural notes under `docs/specs/`
  and zero engine code (`CONTRIBUTING.md` §The spec route for copyleft sources).
- **Published specs and external oracles.** Implement from published format
  documentation (Liberty reference docs, IEEE 1481 SPEF, IEEE 1497 SDF,
  textbook graph/RC delay algorithms) and test differentially by invoking
  OpenSTA / ngspice as external black-box binaries.
- **No unmeasured performance claims.** Every speed or accuracy claim in docs
  must cite the benchmark circuit, corner, hardware, reference version, and
  reproducing command.
- **Public repo.** Nothing from any private 2AM Logic repository (unpublished
  designs, internal fleet topology, unreleased commercial plans) enters code,
  docs, issues, or commit messages here.
- **Siblings first.** Coordinate netlist, waveform, SPICE, and parasitic
  interchange formats with `capsaicin`, `iapyx`, `pex`, `klayout-tools`, and
  `substrate` rather than inventing duplicate schemas.
