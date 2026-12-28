//! Black-box Liberty models of the fixtures, from `chronos::timing_model`:
//! what the views state, a parent of two parallel instances against the flat
//! equivalent on every grid point, the error off the grid and under unequal
//! slews, the hidden checks of `rc_pipeline` under a swept `tap` load, what
//! is refused, byte-identical repeats, and a live OpenSTA read-and-time
//! check, skipped when the oracle is absent.
//!
//! The fixture-specific comparisons and their bounds are documented in
//! `fixtures/README.md` under "Black-box models".

use std::collections::BTreeMap;
use std::error::Error;

use chronos::liberty::{
    parse as parse_library, Direction, Library, SlewThresholds, TimingSense, TimingType,
};
use chronos::netlist::{link, parse as parse_verilog, Netlist};
use chronos::sdc;
use chronos::spef::{self, Spef};
use chronos::sta::{
    self, Analysis, AnalysisOptions, ClockPropagation, InputConstraint, InputReference,
    OutputConstraint, Path, TimingConstraints, TimingResult,
};
use chronos::timing_model::{extract, MacroAxes, MacroModel, MacroRequest, ModelError};
use chronos_harness::fixtures::{self, Fixture};

type R<T> = Result<T, Box<dyn Error>>;

/// The grid-point comparisons: arrivals, slews and slacks within this, in ps.
const EXACT: f64 = 1e-2;

/// The slews of the `comb_mux_adder` tables, in ps.
const COMB_SLEWS: [f64; 6] = [10.0, 15.0, 20.0, 25.0, 30.0, 40.0];
/// The loads of the `comb_mux_adder` tables, in fF.
const COMB_LOADS: [f64; 6] = [2.0, 4.0, 6.0, 8.0, 10.0, 12.0];
/// The slews of the two clocked fixtures' tables, in ps.
const SEQ_SLEWS: [f64; 4] = [10.0, 20.0, 30.0, 40.0];
/// The loads of the `reg_to_reg` tables, in fF.
const REG_LOADS: [f64; 4] = [5.0, 10.0, 15.0, 20.0];
/// The loads of the `rc_pipeline` tables, in fF.
const RC_LOADS: [f64; 6] = [1.0, 2.0, 3.0, 4.0, 5.0, 10.0];

/// A fixture as a block to model: its netlist, constraints and parasitics.
struct Block<'a> {
    library: &'a Library,
    netlist: Netlist<'a>,
    constraints: TimingConstraints,
    spef: Option<Spef>,
}

/// How a parent drives its instances: the slew at each input port and the
/// pin load at each output port.
#[derive(Debug, Clone)]
struct Driven {
    slews: BTreeMap<String, f64>,
    loads: BTreeMap<String, f64>,
}

/// What a parent and its flat equivalent agree on, and the worst of each
/// quantity over a sweep.
#[derive(Debug, Default)]
struct Errors {
    arrival: f64,
    slew: f64,
    slack: f64,
    checks: usize,
}

impl Errors {
    fn see(&mut self, [arrival, slew, slack]: [f64; 3]) {
        self.arrival = self.arrival.max(arrival.abs());
        self.slew = self.slew.max(slew.abs());
        self.slack = self.slack.max(slack.abs());
        self.checks += 1;
    }

    fn within(&self, bound: f64) -> bool {
        self.arrival <= bound && self.slew <= bound && self.slack <= bound
    }

    fn text(&self) -> String {
        format!(
            "{} comparisons, errors arrival {:.4} ps, slew {:.4} ps, slack {:.4} ps",
            self.checks, self.arrival, self.slew, self.slack
        )
    }
}

fn library() -> R<Library> {
    Ok(Library::from_ast(&parse_library(
        &std::fs::read_to_string(fixtures::cells())?,
    )?)?)
}

fn read(path: impl AsRef<std::path::Path>) -> R<String> {
    Ok(std::fs::read_to_string(path)?)
}

/// The fixture as a block, under the SDC file at `sdc`.
fn block_with<'a>(
    fixture: &'a Fixture,
    library: &'a Library,
    sdc: impl AsRef<std::path::Path>,
) -> R<Block<'a>> {
    let verilog = read(fixture.verilog())?;
    let design = parse_verilog(&verilog)?;
    let netlist = link(
        design
            .module(fixture.top())
            .ok_or("the fixture is missing its module")?,
        library,
    )?;
    let constraints = TimingConstraints::try_from(&sdc::parse(&read(sdc)?, &netlist, library)?)?;
    let spef = fixture
        .spef()
        .map(read)
        .transpose()?
        .map(|text| spef::parse(&text))
        .transpose()?;
    Ok(Block {
        library,
        netlist,
        constraints,
        spef,
    })
}

fn block<'a>(fixture: &'a Fixture, library: &'a Library) -> R<Block<'a>> {
    block_with(fixture, library, fixture.sdc())
}

fn axes(slews: &[f64], loads: &[f64]) -> MacroAxes {
    MacroAxes {
        slews_ps: slews.to_vec(),
        loads_ff: loads.to_vec(),
    }
}

fn extract_block(
    block: &Block<'_>,
    axes: MacroAxes,
    reference_loads: BTreeMap<String, f64>,
) -> R<MacroModel> {
    Ok(extract(&MacroRequest {
        netlist: &block.netlist,
        library: block.library,
        constraints: &block.constraints,
        spef: block.spef.as_ref(),
        axes,
        reference_loads_ff: reference_loads,
    })?)
}

fn time(
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
    spef: Option<&Spef>,
) -> R<TimingResult> {
    Ok(sta::analyze_with_options(
        netlist,
        constraints,
        spef,
        &AnalysisOptions::default(),
    )?)
}

fn path<'a>(result: &'a TimingResult, endpoint: &str, analysis: Analysis) -> Option<&'a Path> {
    result
        .paths
        .iter()
        .find(|path| path.endpoint == endpoint && path.analysis == analysis)
}

/// The fixture a model is of, and the Verilog of a parent with two parallel
/// instances of it and of its flat equivalent, where every internal net and
/// instance of a copy carries the prefix `u<k>_`.
struct Case {
    fixture: Fixture,
    slews: &'static [f64],
    loads: &'static [f64],
    parent: &'static str,
    flat: &'static str,
    /// The ports of the parent that no instance owns: the shared clock.
    shared: &'static [&'static str],
}

const COMB_CASE: Case = Case {
    fixture: fixtures::ALL[1],
    slews: &COMB_SLEWS,
    loads: &COMB_LOADS,
    parent: "module parent_comb (a0, b0, sel0, ci0, a1, b1, sel1, ci1, sum0, cout0, sum1, cout1);\n  input a0, b0, sel0, ci0, a1, b1, sel1, ci1;\n  output sum0, cout0, sum1, cout1;\n  comb_mux_adder u0 (.a(a0), .b(b0), .sel(sel0), .ci(ci0), .sum(sum0), .cout(cout0));\n  comb_mux_adder u1 (.a(a1), .b(b1), .sel(sel1), .ci(ci1), .sum(sum1), .cout(cout1));\nendmodule\n",
    flat: "module flat_comb (a0, b0, sel0, ci0, a1, b1, sel1, ci1, sum0, cout0, sum1, cout1);\n  input a0, b0, sel0, ci0, a1, b1, sel1, ci1;\n  output sum0, cout0, sum1, cout1;\n  wire u0_m, u0_n, u0_n1, u0_p, u0_q, u1_m, u1_n, u1_n1, u1_p, u1_q;\n  MUX2 u0_umux (.A(a0), .B(b0), .S(sel0), .Z(u0_m));\n  BUF u0_ubuf (.A(u0_m), .Z(u0_n));\n  NAND2 u0_un1 (.A(u0_n), .B(ci0), .ZN(u0_n1));\n  NAND2 u0_up (.A(u0_n), .B(u0_n1), .ZN(u0_p));\n  NAND2 u0_uq (.A(ci0), .B(u0_n1), .ZN(u0_q));\n  NAND2 u0_usum (.A(u0_p), .B(u0_q), .ZN(sum0));\n  NAND2 u0_uc (.A(u0_n1), .B(u0_n1), .ZN(cout0));\n  MUX2 u1_umux (.A(a1), .B(b1), .S(sel1), .Z(u1_m));\n  BUF u1_ubuf (.A(u1_m), .Z(u1_n));\n  NAND2 u1_un1 (.A(u1_n), .B(ci1), .ZN(u1_n1));\n  NAND2 u1_up (.A(u1_n), .B(u1_n1), .ZN(u1_p));\n  NAND2 u1_uq (.A(ci1), .B(u1_n1), .ZN(u1_q));\n  NAND2 u1_usum (.A(u1_p), .B(u1_q), .ZN(sum1));\n  NAND2 u1_uc (.A(u1_n1), .B(u1_n1), .ZN(cout1));\nendmodule\n",
    shared: &[],
};

const REG_CASE: Case = Case {
    fixture: fixtures::ALL[2],
    slews: &SEQ_SLEWS,
    loads: &REG_LOADS,
    parent: "module parent_reg (clk, din0, din1, dout0, dout1);\n  input clk, din0, din1;\n  output dout0, dout1;\n  reg_to_reg u0 (.clk(clk), .din(din0), .dout(dout0));\n  reg_to_reg u1 (.clk(clk), .din(din1), .dout(dout1));\nendmodule\n",
    flat: "module flat_reg (clk, din0, din1, dout0, dout1);\n  input clk, din0, din1;\n  output dout0, dout1;\n  wire u0_clk1, u0_clk2, u0_q1, u0_n1, u0_n2, u1_clk1, u1_clk2, u1_q1, u1_n1, u1_n2;\n  BUF u0_ckbuf1 (.A(clk), .Z(u0_clk1));\n  BUF u0_ckbuf2 (.A(clk), .Z(u0_clk2));\n  DFF u0_ff1 (.CK(u0_clk1), .D(din0), .Q(u0_q1));\n  INV u0_u1 (.A(u0_q1), .ZN(u0_n1));\n  BUF u0_ubuf (.A(u0_n1), .Z(u0_n2));\n  DFF u0_ff2 (.CK(u0_clk2), .D(u0_n2), .Q(dout0));\n  BUF u1_ckbuf1 (.A(clk), .Z(u1_clk1));\n  BUF u1_ckbuf2 (.A(clk), .Z(u1_clk2));\n  DFF u1_ff1 (.CK(u1_clk1), .D(din1), .Q(u1_q1));\n  INV u1_u1 (.A(u1_q1), .ZN(u1_n1));\n  BUF u1_ubuf (.A(u1_n1), .Z(u1_n2));\n  DFF u1_ff2 (.CK(u1_clk2), .D(u1_n2), .Q(dout1));\nendmodule\n",
    shared: &["clk"],
};

const RC_CASE: Case = Case {
    fixture: fixtures::RC_PIPELINE,
    slews: &SEQ_SLEWS,
    loads: &RC_LOADS,
    parent: "module parent_rc (clk, din0, din1, dout0, dout1, tap0, tap1);\n  input clk, din0, din1;\n  output dout0, dout1, tap0, tap1;\n  rc_pipeline u0 (.clk(clk), .din(din0), .dout(dout0), .tap(tap0));\n  rc_pipeline u1 (.clk(clk), .din(din1), .dout(dout1), .tap(tap1));\nendmodule\n",
    flat: "module flat_rc (clk, din0, din1, dout0, dout1, tap0, tap1);\n  input clk, din0, din1;\n  output dout0, dout1, tap0, tap1;\n  wire u0_ck, u0_n1, u1_ck, u1_n1;\n  BUF u0_ckbuf (.A(clk), .Z(u0_ck));\n  DFF u0_ff1 (.CK(u0_ck), .D(din0), .Q(tap0));\n  INV u0_u1 (.A(tap0), .ZN(u0_n1));\n  DFF u0_ff2 (.CK(u0_ck), .D(u0_n1), .Q(dout0));\n  BUF u1_ckbuf (.A(clk), .Z(u1_ck));\n  DFF u1_ff1 (.CK(u1_ck), .D(din1), .Q(tap1));\n  INV u1_u1 (.A(tap1), .ZN(u1_n1));\n  DFF u1_ff2 (.CK(u1_ck), .D(u1_n1), .Q(dout1));\nendmodule\n",
    shared: &["clk"],
};

/// The block port a parent port drives or is driven by: `din0` is `din`, and
/// a shared port is itself.
fn block_port(case: &Case, port: &str) -> String {
    if case.shared.contains(&port) {
        port.to_owned()
    } else {
        port.trim_end_matches(['0', '1']).to_owned()
    }
}

/// The constraints of the parent of `case`, driven as `driven` states: the
/// fixture's input delays and output delays, moved to the parent ports.
fn parent_constraints(case: &Case, block: &Block<'_>, driven: &Driven) -> TimingConstraints {
    let mut constraints = TimingConstraints::default();
    constraints.clocks = block.constraints.clocks.clone();
    for (port, slew) in &driven.slews {
        let given = &block.constraints.inputs[&block_port(case, port)];
        constraints.inputs.insert(
            port.clone(),
            InputConstraint {
                arrival_min: given.arrival_min,
                arrival_max: given.arrival_max,
                transition_rise: *slew,
                transition_fall: *slew,
                reference: given.reference.clone(),
            },
        );
    }
    for (port, load) in &driven.loads {
        let given = &block.constraints.outputs[&block_port(case, port)];
        constraints.outputs.insert(
            port.clone(),
            OutputConstraint {
                clock: given.clock.clone(),
                delay_min: given.delay_min,
                delay_max: given.delay_max,
                pin_load: *load,
            },
        );
    }
    constraints
}

/// The flat equivalent of the parent: the fixture's wire loads on the nets
/// of each copy, its output wire loads on the parent ports, and its
/// parasitics on the nets of each copy.
fn flat_constraints(case: &Case, block: &Block<'_>, driven: &Driven) -> TimingConstraints {
    let mut constraints = parent_constraints(case, block, driven);
    for (name, cap) in &block.constraints.wire_caps {
        let output = block
            .netlist
            .net(name)
            .is_some_and(|net| net.port.is_some());
        for copy in ["u0_", "u1_"] {
            let key = if output {
                format!("{name}{}", &copy[1..2])
            } else {
                format!("{copy}{name}")
            };
            constraints.wire_caps.insert(key, *cap);
        }
    }
    constraints
}

/// The parasitics of the block, once per copy, with every name prefixed.
fn flat_spef(block: &Block<'_>) -> R<Option<Spef>> {
    let Some(spef) = &block.spef else {
        return Ok(None);
    };
    let delimiter = spef.header.delimiter;
    let node = |name: &str, prefix: &str| match name.split_once(delimiter) {
        Some((instance, pin)) => format!("{prefix}{instance}{delimiter}{pin}"),
        None => format!("{prefix}{name}"),
    };
    let mut out = String::from(
        "*SPEF \"IEEE 1481-1999\"\n*DESIGN \"flat\"\n*DIVIDER /\n*DELIMITER :\n\
         *BUS_DELIMITER [ ]\n*T_UNIT 1 PS\n*C_UNIT 1 FF\n*R_UNIT 1 OHM\n*L_UNIT 1 HENRY\n\n",
    );
    for prefix in ["u0_", "u1_"] {
        for net in &spef.nets {
            let total: f64 = net.capacitors.iter().map(|cap| cap.cap_ff).sum();
            // A net that is a port of the block is a port of the parent.
            let is_port = block
                .netlist
                .net(&net.name)
                .is_some_and(|bit| bit.port.is_some());
            let net_name = if is_port {
                format!("{}{}", net.name, &prefix[1..2])
            } else {
                node(&net.name, prefix)
            };
            // A node named for the net itself is the port.
            let node = |name: &str| {
                if name == net.name {
                    net_name.clone()
                } else {
                    node(name, prefix)
                }
            };
            out.push_str(&format!("*D_NET {net_name} {total}\n*CONN\n"));
            for connection in &net.connections {
                // The port of the block is a port of the parent: `tap` is
                // `tap0` in the first copy.
                let name = match connection.kind {
                    spef::ConnectionKind::Port => node(&connection.node),
                    spef::ConnectionKind::InstancePin => node(&connection.node),
                };
                let kind = match connection.kind {
                    spef::ConnectionKind::Port => "*P",
                    spef::ConnectionKind::InstancePin => "*I",
                };
                let direction = match connection.direction {
                    Direction::Input => "I",
                    Direction::Output => "O",
                    Direction::Inout => "B",
                    Direction::Internal => "I",
                };
                out.push_str(&format!("{kind} {name} {direction}\n"));
            }
            out.push_str("*CAP\n");
            for (index, cap) in net.capacitors.iter().enumerate() {
                let from = node(&cap.node);
                match &cap.other {
                    Some(other) => {
                        out.push_str(&format!("{index} {from} {} {}\n", node(other), cap.cap_ff))
                    }
                    None => out.push_str(&format!("{index} {from} {}\n", cap.cap_ff)),
                }
            }
            out.push_str("*RES\n");
            for (index, res) in net.resistors.iter().enumerate() {
                out.push_str(&format!(
                    "{index} {} {} {}\n",
                    node(&res.from),
                    node(&res.to),
                    res.ohms
                ));
            }
            out.push_str("*END\n\n");
        }
    }
    Ok(Some(spef::parse(&out)?))
}

/// One parent of `case` driven as `driven` states, timed with its flat
/// equivalent, and what differs.
fn compare(
    case: &Case,
    block: &Block<'_>,
    model: &MacroModel,
    driven: &Driven,
    late_view_for_min: bool,
) -> R<Errors> {
    let mut errors = Errors::default();
    let constraints = parent_constraints(case, block, driven);
    let flat_source = parse_verilog(case.flat)?;
    let flat = link(&flat_source.modules[0], block.library)?;
    let flat_result = time(
        &flat,
        &flat_constraints(case, block, driven),
        flat_spef(block)?.as_ref(),
    )?;
    let outputs: Vec<&String> = driven.loads.keys().collect();
    for analysis in [Analysis::Min, Analysis::Max] {
        let view = if late_view_for_min {
            Analysis::Max
        } else {
            analysis
        };
        let source = parse_verilog(case.parent)?;
        let parent = link(&source.modules[0], &model.view(view).library)?;
        let result = time(&parent, &constraints, None)?;
        for output in &outputs {
            let (Some(here), Some(there)) = (
                path(&result, output, analysis),
                path(&flat_result, output, analysis),
            ) else {
                return Err(format!("no {analysis} path to {output}").into());
            };
            errors.see([
                here.arrival - there.arrival,
                here.points.last().unwrap().slew - there.points.last().unwrap().slew,
                here.slack - there.slack,
            ]);
        }
        if late_view_for_min {
            continue;
        }
        // Every boundary data check of the parent, by slack: the flat checks
        // are at the register pins the model hides, so the flat paths that
        // start where the boundary path starts are its reference.
        for here in result
            .paths
            .iter()
            .filter(|path| path.analysis == analysis && !outputs.contains(&&path.endpoint))
        {
            let start = &here.startpoint;
            let Some(worst) = flat_result
                .paths
                .iter()
                .filter(|path| path.analysis == analysis && &path.startpoint == start)
                .map(|path| path.slack)
                .min_by(f64::total_cmp)
            else {
                return Err(format!(
                    "no flat {analysis} check from {start} for {}",
                    here.endpoint
                )
                .into());
            };
            errors.see([0.0, 0.0, here.slack - worst]);
        }
    }
    Ok(errors)
}

/// Drives every instance of `case` at `slew`, `output` loaded at `load` and
/// the other outputs at their reference loads.
fn driven(case: &Case, block: &Block<'_>, slew: f64, output: &str, load: f64) -> Driven {
    let mut slews = BTreeMap::new();
    let mut loads = BTreeMap::new();
    for port in block.netlist.nets.iter().filter(|bit| bit.port.is_some()) {
        if case.shared.contains(&port.name.as_str()) {
            continue;
        }
        for copy in ["0", "1"] {
            let name = format!("{}{copy}", port.name);
            if port.port == Some(Direction::Input) {
                slews.insert(name, slew);
            } else if port.name == output {
                loads.insert(name, load);
            } else {
                loads.insert(name, block.constraints.outputs[&port.name].pin_load);
            }
        }
    }
    for shared in case.shared {
        let name = shared.to_string();
        slews.insert(name.clone(), slew);
        loads.remove(&name);
    }
    Driven { slews, loads }
}

/// Drives the clocked fixtures with the clock and the data at their own
/// slews.
fn driven_clocked(
    case: &Case,
    block: &Block<'_>,
    clock: f64,
    data: f64,
    output: &str,
    load: f64,
) -> Driven {
    let mut driven = driven(case, block, data, output, load);
    if let Some(given) = driven.slews.get_mut("clk") {
        *given = clock;
    }
    driven
}

#[test]
fn views_parse_and_state_the_block() -> R<()> {
    let library = library()?;
    let expected = [
        (
            &fixtures::ALL[1],
            &COMB_SLEWS[..],
            &COMB_LOADS[..],
            &[("a", 2.0), ("b", 2.0), ("sel", 2.5), ("ci", 4.0)][..],
        ),
        (
            &fixtures::ALL[2],
            &SEQ_SLEWS[..],
            &REG_LOADS[..],
            &[("clk", 4.0), ("din", 2.0)][..],
        ),
        (
            &fixtures::RC_PIPELINE,
            &SEQ_SLEWS[..],
            &RC_LOADS[..],
            &[("clk", 2.0), ("din", 2.0)][..],
        ),
    ];
    for (fixture, slews, loads, caps) in expected {
        let block = block(fixture, &library)?;
        let model = extract_block(&block, axes(slews, loads), Default::default())?;
        let threshold = SlewThresholds {
            lower_rise: 20.0,
            upper_rise: 80.0,
            lower_fall: 20.0,
            upper_fall: 80.0,
            derate: 1.0,
        };
        for view in &model.views {
            let cell = view
                .library
                .cell(fixture.top())
                .ok_or("the cell of the block")?;
            let ports: Vec<(&str, Direction)> = cell
                .pins
                .iter()
                .map(|pin| (pin.name.as_str(), pin.direction))
                .collect();
            let block_ports: Vec<(&str, Direction)> = block
                .netlist
                .nets
                .iter()
                .filter_map(|bit| bit.port.map(|direction| (bit.name.as_str(), direction)))
                .collect();
            assert_eq!(ports, block_ports, "{} ports of {fixture:?}", view.analysis);
            for (name, cap) in caps {
                assert_eq!(
                    cell.pin(name).ok_or("an input")?.capacitance,
                    Some(*cap),
                    "{name} in the {} view",
                    view.analysis
                );
            }
            assert_eq!(view.library.slew_thresholds, threshold);
            assert_eq!(
                view.library.delay_thresholds,
                chronos::liberty::DelayThresholds::default()
            );
            assert!(view.liberty.starts_with(&format!(
                "/* {}: black-box NLDM timing model of a block, {} analysis",
                fixture.top(),
                view.analysis
            )));
        }
        let max = model
            .view(Analysis::Max)
            .library
            .cell(fixture.top())
            .ok_or("the cell")?;
        assert!(
            max.pin("clk").is_some() == (fixture.top() != "comb_mux_adder"),
            "a clock pin where there are registers"
        );
        let summary = &model.summary;
        assert_eq!(summary.cell, fixture.top());
        assert_eq!(summary.axes, axes(slews, loads));
        assert_eq!(
            summary
                .inputs
                .iter()
                .map(|input| input.capacitance_ff)
                .collect::<Vec<_>>(),
            caps.iter().map(|(_, cap)| *cap).collect::<Vec<_>>()
        );
        let json = serde_json::from_str::<serde_json::Value>(&summary.to_json())?;
        assert_eq!(json["cell"], fixture.top());
        assert_eq!(json["wire_model"], "Elmore");
        assert!(json["hidden_checks"].is_array());
    }
    Ok(())
}

#[test]
fn boundary_checks_include_pins_also_reached_by_an_internal_launch() -> R<()> {
    let library = library()?;
    let flat = parse_verilog(
        "module conv (clk, din, dout);
           input clk, din; output dout;
           wire ck, q, d;
           BUF ckbuf (.A(clk), .Z(ck));
           DFF ff1 (.CK(ck), .D(din), .Q(q));
           NAND2 u1 (.A(q), .B(din), .ZN(d));
           DFF ff2 (.CK(ck), .D(d), .Q(dout));
         endmodule",
    )?;
    let netlist = link(&flat.modules[0], &library)?;
    let sdc = "create_clock -name clk -period 200 -waveform {0 100} [get_ports clk]
               set_propagated_clock [get_clocks clk]
               set_input_transition 20 [get_ports {clk din}]
               set_input_delay 0 -clock clk [get_ports din]
               set_load 3 [get_nets din]
               set_load -pin_load 10 [get_ports dout]
               set_output_delay 0 -clock clk [get_ports dout]";
    let block = Block {
        library: &library,
        constraints: TimingConstraints::try_from(&sdc::parse(sdc, &netlist, &library)?)?,
        netlist,
        spef: None,
    };
    let reference = time(&block.netlist, &block.constraints, None)?;
    assert_eq!(
        path(&reference, "ff2/D", Analysis::Max).unwrap().startpoint,
        "ff1"
    );

    let model = extract_block(&block, axes(&SEQ_SLEWS, &REG_LOADS), Default::default())?;
    let parent = parse_verilog(
        "module top (clk, din, dout);
           input clk, din; output dout;
           conv u (.clk(clk), .din(din), .dout(dout));
         endmodule",
    )?;
    for view in &model.views {
        // 3 fF of wire plus 2 fF each from DFF/D and NAND2/B.
        assert_eq!(
            view.library
                .cell("conv")
                .unwrap()
                .pin("din")
                .unwrap()
                .capacitance,
            Some(7.0)
        );
        let macro_netlist = link(&parent.modules[0], &view.library)?;
        for clock_slew in SEQ_SLEWS {
            for data_slew in SEQ_SLEWS {
                let mut driven = block.constraints.clone();
                driven.wire_caps.clear();
                let clock = driven.inputs.get_mut("clk").unwrap();
                (clock.transition_rise, clock.transition_fall) = (clock_slew, clock_slew);
                let data = driven.inputs.get_mut("din").unwrap();
                (data.transition_rise, data.transition_fall) = (data_slew, data_slew);
                // Make the boundary path visible in the flat worst-path report.
                (data.arrival_min, data.arrival_max) = (-1000.0, 1000.0);
                let macro_result = time(&macro_netlist, &driven, None)?;
                driven.wire_caps.clone_from(&block.constraints.wire_caps);
                let flat_result = time(&block.netlist, &driven, None)?;
                let worst = ["ff1/D", "ff2/D"]
                    .map(|pin| path(&flat_result, pin, view.analysis).unwrap())
                    .map(|path| {
                        assert_eq!(path.startpoint, "din");
                        path.slack
                    })
                    .into_iter()
                    .reduce(f64::min)
                    .unwrap();
                let modeled = path(&macro_result, "u/din", view.analysis).unwrap().slack;
                assert!(
                    (modeled - worst).abs() <= EXACT,
                    "{} at clock slew {clock_slew}, data slew {data_slew}: macro {modeled} ps, flat {worst} ps",
                    view.analysis
                );
            }
        }
    }
    Ok(())
}

#[test]
fn clock_to_output_requires_both_edges() -> R<()> {
    let mut library = library()?;
    let dff = library
        .cells
        .iter_mut()
        .find(|cell| cell.name == "DFF")
        .unwrap();
    let q = dff.pins.iter_mut().find(|pin| pin.name == "Q").unwrap();
    q.timing[0].timing_sense = Some(TimingSense::PositiveUnate);
    let block = block(&fixtures::ALL[2], &library)?;
    let error =
        extract_block(&block, axes(&SEQ_SLEWS, &REG_LOADS), Default::default()).unwrap_err();
    assert!(matches!(
        error.downcast_ref::<ModelError>(),
        Some(ModelError::MissingArrival { path, edge: sta::Transition::Fall, .. })
            if path == "dout from the clock"
    ));
    Ok(())
}

#[test]
fn setup_only_input_emits_no_hold_table() -> R<()> {
    let mut library = library()?;
    let dff = library
        .cells
        .iter_mut()
        .find(|cell| cell.name == "DFF")
        .unwrap();
    let d = dff.pins.iter_mut().find(|pin| pin.name == "D").unwrap();
    d.timing
        .retain(|arc| arc.timing_type == Some(TimingType::SetupRising));
    let block = block(&fixtures::ALL[2], &library)?;
    let model = extract_block(&block, axes(&SEQ_SLEWS, &REG_LOADS), Default::default())?;
    for view in &model.views {
        let cell = view.library.cell("reg_to_reg").unwrap();
        let din = cell.pin("din").unwrap();
        assert_eq!(din.timing.len(), 1);
        assert_eq!(din.timing[0].timing_type, Some(TimingType::SetupRising));
        assert!(din.timing[0].rise_constraint.is_some());
        assert!(din.timing[0].fall_constraint.is_some());
    }
    Ok(())
}

#[test]
fn comb_mux_adder_tables_follow_its_arcs() -> R<()> {
    let library = library()?;
    let block = block(&fixtures::ALL[1], &library)?;
    let model = extract_block(&block, axes(&COMB_SLEWS, &COMB_LOADS), Default::default())?;
    let max = model
        .view(Analysis::Max)
        .library
        .cell("comb_mux_adder")
        .ok_or("the cell")?;
    let min = model
        .view(Analysis::Min)
        .library
        .cell("comb_mux_adder")
        .ok_or("the cell")?;
    fn arc<'a>(
        cell: &'a chronos::liberty::Cell,
        output: &str,
        input: &str,
    ) -> &'a chronos::liberty::TimingArc {
        cell.pin(output)
            .unwrap()
            .timing
            .iter()
            .find(|arc| arc.related_pin.as_deref() == Some(input))
            .unwrap()
    }
    // The polarity of the paths. a reaches cout through BUF, NAND and NAND:
    // two inversions, positive_unate. It reaches sum through p, which n
    // drives directly and through n1, so with both polarities: non_unate.
    // The select arc is non_unate, and ci reaches q directly and through n1,
    // so sum sees either polarity of ci; cout is NAND(n1, n1), two
    // inversions from ci: positive_unate.
    for (output, input) in [("cout", "a"), ("cout", "b"), ("cout", "ci")] {
        assert_eq!(
            arc(max, output, input).timing_sense,
            Some(TimingSense::PositiveUnate),
            "{input} -> {output}"
        );
    }
    for (output, input) in [
        ("sum", "a"),
        ("sum", "b"),
        ("sum", "sel"),
        ("sum", "ci"),
        ("cout", "sel"),
    ] {
        assert_eq!(
            arc(max, output, input).timing_sense,
            Some(TimingSense::NonUnate),
            "{input} -> {output}"
        );
    }
    // The fixture's README, with every input at 20 ps and cout at 6 fF: ci
    // falls into n1 in 18.0 ps and n1 -> cout rises in 21.0 ps under Max,
    // behind n1's 18.0 ps; under Min ci rises into n1 in 16.75 ps and
    // n1 -> cout rises in 20.7 ps behind 17.0 ps.
    let table =
        |cell: &chronos::liberty::Cell, output: &str, input: &str| match &arc(cell, output, input)
            .cell_rise
        {
            Some(chronos::liberty::Table::Two { table, .. }) => table.eval(20.0, 6.0),
            _ => panic!("two axes"),
        };
    assert!(
        (table(max, "cout", "ci") - 39.0).abs() < 1e-9,
        "{}",
        table(max, "cout", "ci")
    );
    assert!(
        (table(min, "cout", "ci") - 38.7).abs() < 1e-9,
        "{}",
        table(min, "cout", "ci")
    );
    assert!(model.summary.hidden_checks.is_empty());
    Ok(())
}

#[test]
fn parallel_instances_match_the_flat_block_on_the_grid() -> R<()> {
    let library = library()?;
    for case in [&COMB_CASE, &REG_CASE, &RC_CASE] {
        let block = block(&case.fixture, &library)?;
        let model = extract_block(&block, axes(case.slews, case.loads), Default::default())?;
        let mut errors = Errors::default();
        let outputs: Vec<String> = block
            .netlist
            .nets
            .iter()
            .filter(|bit| bit.port == Some(Direction::Output))
            .map(|bit| bit.name.clone())
            .collect();
        let clocked = !case.shared.is_empty();
        for &clock in case.slews {
            for &slew in case.slews {
                if !clocked && clock != case.slews[0] {
                    break;
                }
                for output in &outputs {
                    for &load in case.loads {
                        let driven = if clocked {
                            driven_clocked(case, &block, clock, slew, output, load)
                        } else {
                            driven(case, &block, slew, output, load)
                        };
                        let seen = compare(case, &block, &model, &driven, false)?;
                        errors.see([seen.arrival, seen.slew, seen.slack]);
                        errors.checks += seen.checks.saturating_sub(1);
                    }
                }
            }
        }
        eprintln!("{} on the grid: {}", case.fixture.top(), errors.text());
        assert!(errors.checks > 0);
        assert!(
            errors.within(EXACT),
            "{} on the grid: {}",
            case.fixture.top(),
            errors.text()
        );
    }
    Ok(())
}

#[test]
fn late_view_fails_the_min_comparison() -> R<()> {
    let library = library()?;
    let case = &COMB_CASE;
    let block = block(&case.fixture, &library)?;
    let model = extract_block(&block, axes(case.slews, case.loads), Default::default())?;
    let mut failures = 0;
    for &slew in case.slews {
        for output in ["sum", "cout"] {
            for &load in case.loads {
                let driven = driven(case, &block, slew, output, load);
                let right = compare(case, &block, &model, &driven, false)?;
                assert!(right.within(EXACT));
                let wrong = compare(case, &block, &model, &driven, true)?;
                if !wrong.within(EXACT) {
                    failures += 1;
                }
            }
        }
    }
    eprintln!(
        "comb_mux_adder, the max view under Min: {failures} of {} cases fail",
        COMB_SLEWS.len() * 2 * COMB_LOADS.len()
    );
    assert!(failures > 0, "the late view must not pass as the early one");
    Ok(())
}

/// The bound on the off-grid error, in ps, for each fixture: the tables are
/// sampled at the grid points and interpolated between them.
const OFF_GRID: [f64; 3] = [0.2, 0.2, 0.2];

#[test]
fn off_grid_points_stay_within_the_documented_bounds() -> R<()> {
    let library = library()?;
    let cases = [
        (&COMB_CASE, 22.0, "sum", 7.0, 0),
        (&REG_CASE, 25.0, "dout", 12.0, 1),
        (&RC_CASE, 25.0, "tap", 2.5, 2),
    ];
    for (case, slew, output, load, at) in cases {
        let block = block(&case.fixture, &library)?;
        let model = extract_block(&block, axes(case.slews, case.loads), Default::default())?;
        let driven = if case.shared.is_empty() {
            driven(case, &block, slew, output, load)
        } else {
            driven_clocked(case, &block, slew, slew, output, load)
        };
        let errors = compare(case, &block, &model, &driven, false)?;
        eprintln!(
            "{} off the grid (slew {slew} ps, {output} at {load} fF): {}",
            case.fixture.top(),
            errors.text()
        );
        assert!(
            errors.within(OFF_GRID[at]),
            "{} off the grid: {}",
            case.fixture.top(),
            errors.text()
        );
    }
    Ok(())
}

/// The bound on the error under unequal on-grid slews in `comb_mux_adder`, in ps.
const UNEQUAL: f64 = 1.0;

#[test]
fn unequal_on_grid_slews_in_comb_mux_adder() -> R<()> {
    let library = library()?;
    let case = &COMB_CASE;
    let block = block(&case.fixture, &library)?;
    let model = extract_block(&block, axes(case.slews, case.loads), Default::default())?;
    let mut driven = driven(case, &block, 20.0, "sum", 8.0);
    for ci in ["ci0", "ci1"] {
        driven.slews.insert(ci.to_owned(), 25.0);
    }
    for (cout, load) in [("cout0", 6.0), ("cout1", 6.0)] {
        driven.loads.insert(cout.to_owned(), load);
    }
    let mut errors = Errors::default();
    // Per analysis: the early and the late paths reconverge differently.
    let early = compare_per_analysis(case, &block, &model, &driven, Analysis::Min)?;
    let late = compare_per_analysis(case, &block, &model, &driven, Analysis::Max)?;
    errors.see([early.arrival, early.slew, early.slack]);
    errors.see([late.arrival, late.slew, late.slack]);
    eprintln!(
        "comb_mux_adder, ci at 25 ps and the rest at 20 ps: Min {}",
        early.text()
    );
    eprintln!(
        "comb_mux_adder, ci at 25 ps and the rest at 20 ps: Max {}",
        late.text()
    );
    assert!(errors.within(UNEQUAL), "ci at 25 ps: {}", errors.text());
    Ok(())
}

/// The errors of one analysis alone.
fn compare_per_analysis(
    case: &Case,
    block: &Block<'_>,
    model: &MacroModel,
    driven: &Driven,
    analysis: Analysis,
) -> R<Errors> {
    let mut errors = Errors::default();
    let source = parse_verilog(case.parent)?;
    let parent = link(&source.modules[0], &model.view(analysis).library)?;
    let result = time(&parent, &parent_constraints(case, block, driven), None)?;
    let flat_source = parse_verilog(case.flat)?;
    let flat = link(&flat_source.modules[0], block.library)?;
    let flat_result = time(
        &flat,
        &flat_constraints(case, block, driven),
        flat_spef(block)?.as_ref(),
    )?;
    for output in driven.loads.keys() {
        let (here, there) = (
            path(&result, output, analysis).unwrap(),
            path(&flat_result, output, analysis).unwrap(),
        );
        errors.see([
            here.arrival - there.arrival,
            here.points.last().unwrap().slew - there.points.last().unwrap().slew,
            here.slack - there.slack,
        ]);
    }
    Ok(errors)
}

#[test]
fn rc_pipeline_hidden_checks_follow_the_tap_load() -> R<()> {
    let library = library()?;
    let fixture = &fixtures::RC_PIPELINE;
    let block = block(fixture, &library)?;
    let mut violations = Vec::new();
    for tap in [1.0, 2.0, 3.0, 4.0, 5.0] {
        let model = extract_block(
            &block,
            axes(&SEQ_SLEWS, &RC_LOADS),
            [("tap".to_owned(), tap)].into(),
        )?;
        let mut constraints = block.constraints.clone();
        constraints.outputs.get_mut("tap").unwrap().pin_load = tap;
        let flat = time(&block.netlist, &constraints, block.spef.as_ref())?;
        let summary = &model.summary;
        assert_eq!(
            summary
                .outputs
                .iter()
                .find(|output| output.name == "tap")
                .unwrap()
                .reference_load_ff,
            tap
        );
        for analysis in [Analysis::Min, Analysis::Max] {
            let here = summary
                .hidden_checks
                .iter()
                .find(|check| check.endpoint == "ff2/D" && check.analysis == analysis)
                .ok_or("ff2/D in the summary")?;
            let there = path(&flat, "ff2/D", analysis).unwrap();
            assert!(
                (here.slack_ps - there.slack).abs() < EXACT,
                "ff2/D under {analysis} at tap {tap} fF: {} vs {}",
                here.slack_ps,
                there.slack
            );
            let here1 = summary
                .hidden_checks
                .iter()
                .find(|check| check.endpoint == "ff1/D" && check.analysis == analysis)
                .unwrap();
            let there1 = path(&flat, "ff1/D", analysis).unwrap();
            assert!((here1.slack_ps - there1.slack).abs() < EXACT);
        }
        let boundary: Vec<f64> = flat
            .paths
            .iter()
            .filter(|path| ["dout", "tap"].contains(&path.endpoint.as_str()))
            .map(|path| path.slack)
            .collect();
        if summary.worst_negative_slack_ps() < 0.0 && boundary.iter().all(|&slack| slack >= 0.0) {
            violations.push(tap);
        }
        eprintln!(
            "rc_pipeline at tap {tap} fF: ff2/D setup {} ps, hold {} ps; worst hidden slack {} ps",
            summary
                .hidden_checks
                .iter()
                .find(|c| c.endpoint == "ff2/D" && c.analysis == Analysis::Max)
                .unwrap()
                .slack_ps,
            summary
                .hidden_checks
                .iter()
                .find(|c| c.endpoint == "ff2/D" && c.analysis == Analysis::Min)
                .unwrap()
                .slack_ps,
            summary.worst_negative_slack_ps()
        );
    }
    let [only] = violations[..] else {
        return Err(format!("one tap load with a hidden violation and passing boundary checks, found {violations:?}").into());
    };
    let model = extract_block(
        &block,
        axes(&SEQ_SLEWS, &RC_LOADS),
        [("tap".to_owned(), only)].into(),
    )?;
    let summary = &model.summary;
    let violations: Vec<_> = summary.violations().collect();
    assert_eq!(violations.len(), 1, "one internal violation");
    assert_eq!(
        (violations[0].endpoint.as_str(), violations[0].analysis),
        ("ff2/D", Analysis::Max)
    );
    assert_eq!(violations[0].check, TimingType::SetupRising);
    let json = serde_json::from_str::<serde_json::Value>(&summary.to_json())?;
    assert_eq!(json["violations"][0]["endpoint"], "ff2/D");
    assert_eq!(json["violations"][0]["analysis"], "max");
    Ok(())
}

#[test]
fn unsupported_constructs_are_refused() -> R<()> {
    let library = library()?;
    let grid = axes(&SEQ_SLEWS, &REG_LOADS);
    let extract_with = |block: &Block<'_>| {
        extract(&MacroRequest {
            netlist: &block.netlist,
            library: block.library,
            constraints: &block.constraints,
            spef: block.spef.as_ref(),
            axes: grid.clone(),
            reference_loads_ff: Default::default(),
        })
    };

    // A timing exception.
    let exception = block_with(
        &fixtures::ALL[2],
        &library,
        fixtures::root().join("reg_to_reg/exceptions/false_to_pin.sdc"),
    )?;
    assert!(matches!(
        extract_with(&exception),
        Err(ModelError::TimingException {
            command: "set_false_path"
        })
    ));
    // Several clocks.
    let two_clocks = format!(
        "{}\ncreate_clock -name clk2 -period 100\n",
        read(fixtures::ALL[2].sdc())?
    );
    let dir = std::env::temp_dir().join(format!("chronos-macro-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("two_clocks.sdc");
    std::fs::write(&path, two_clocks)?;
    let two = block_with(&fixtures::ALL[2], &library, &path)?;
    assert_eq!(
        extract_with(&two),
        Err(ModelError::Clocks {
            found: vec!["clk".to_owned(), "clk2".to_owned()]
        })
    );
    // A generated clock is outside the SDC reader.
    let generated = format!("{}\ncreate_generated_clock -name gclk -source [get_ports clk] -divide_by 2 [get_ports clk]\n", read(fixtures::ALL[2].sdc())?);
    std::fs::write(&path, generated)?;
    let verilog = read(fixtures::ALL[2].verilog())?;
    let design = parse_verilog(&verilog)?;
    let netlist = link(design.module("reg_to_reg").unwrap(), &library)?;
    assert!(sdc::parse(&read(&path)?, &netlist, &library).is_err());
    // An asynchronous reset check.
    let reset = block(&fixtures::ALL[3], &library)?;
    assert!(
        matches!(
            extract_with(&reset),
            Err(ModelError::AsyncResetCheck { .. })
        ),
        "{:?}",
        extract_with(&reset)
    );
    // An arc the analysis does not read.
    let three_state = read(fixtures::cells())?.replacen(
        "timing_type : combinational;",
        "timing_type : three_state_rise;",
        1,
    );
    let library3 = Library::from_ast(&parse_library(&three_state)?)?;
    let chained = block(&fixtures::ALL[0], &library3)?;
    assert_eq!(
        extract_with(&chained),
        Err(ModelError::UnhandledArc {
            pin: "u1/ZN".to_owned(),
            timing_type: Some(TimingType::ThreeStateRise)
        })
    );
    // A latch.
    let latched = read(fixtures::cells())?.replacen(
        "  /* Buffer. A -> Z, positive_unate.",
        "  cell (DLAT) { pin (G) { direction : input; capacitance : 1.0; } pin (D) { direction : input; capacitance : 1.0; } pin (Q) { direction : output; } latch (IQ, IQN) { enable : \"G\"; data_in : \"D\"; } }\n  /* Buffer. A -> Z, positive_unate.",
        1,
    );
    let library_l = Library::from_ast(&parse_library(&latched)?)?;
    let design = parse_verilog("module top (g, d, q);\n  input g, d;\n  output q;\n  DLAT u0 (.G(g), .D(d), .Q(q));\nendmodule\n")?;
    let netlist = link(&design.modules[0], &library_l)?;
    let constraints = TimingConstraints {
        clocks: [(
            "clk".to_owned(),
            chronos::sta::Clock {
                period: 100.0,
                waveform: vec![0.0, 50.0],
                propagation: ClockPropagation::Ideal,
                sources: Vec::new(),
                ..Default::default()
            },
        )]
        .into(),
        inputs: [
            (
                "g".to_owned(),
                InputConstraint {
                    arrival_min: 0.0,
                    arrival_max: 0.0,
                    transition_rise: 20.0,
                    transition_fall: 20.0,
                    reference: InputReference::Unclocked,
                },
            ),
            (
                "d".to_owned(),
                InputConstraint {
                    arrival_min: 0.0,
                    arrival_max: 0.0,
                    transition_rise: 20.0,
                    transition_fall: 20.0,
                    reference: InputReference::Unclocked,
                },
            ),
        ]
        .into(),
        outputs: [(
            "q".to_owned(),
            OutputConstraint {
                clock: "clk".to_owned(),
                delay_min: 1.0,
                delay_max: 5.0,
                pin_load: 1.0,
            },
        )]
        .into(),
        wire_caps: Default::default(),
        exceptions: Vec::new(),
    };
    let latched_model = extract(&MacroRequest {
        netlist: &netlist,
        library: &library_l,
        constraints: &constraints,
        spef: None,
        axes: grid.clone(),
        reference_loads_ff: Default::default(),
    });
    assert_eq!(
        latched_model,
        Err(ModelError::Latch {
            instance: "u0".to_owned(),
            cell: "DLAT".to_owned()
        })
    );
    // An input the SDC file does not constrain.
    let unconstrained = read(fixtures::ALL[1].sdc())?
        .replace(
            "set_input_transition 20 [all_inputs]",
            "set_input_transition 20 [get_ports a b sel]",
        )
        .replace("set_input_delay 10 -clock vclk [get_ports ci]\n", "");
    std::fs::write(&path, unconstrained)?;
    let comb = block_with(&fixtures::ALL[1], &library, &path)?;
    assert_eq!(
        extract(&MacroRequest {
            netlist: &comb.netlist,
            library: &library,
            constraints: &comb.constraints,
            spef: None,
            axes: axes(&COMB_SLEWS, &COMB_LOADS),
            reference_loads_ff: Default::default()
        }),
        Err(ModelError::UnconstrainedInput {
            port: "ci".to_owned()
        })
    );
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

#[test]
fn external_clock_latency_is_excluded_from_liberty_and_retained_in_hidden_checks() -> R<()> {
    let library = library()?;
    let grid = axes(&[10.0, 20.0], &[2.0, 4.0]);
    for (name, propagation) in [
        ("inv_chain", ClockPropagation::Ideal),
        ("reg_to_reg", ClockPropagation::Propagated),
        ("reg_to_reg", ClockPropagation::Ideal),
    ] {
        let fixture = fixtures::by_name(name).ok_or("fixture")?;
        let mut block = block(fixture, &library)?;
        for clock in block.constraints.clocks.values_mut() {
            clock.propagation = propagation;
        }
        let baseline = extract_block(&block, grid.clone(), Default::default())?;
        // Only the ideal register clock pays the network estimate in hidden checks.
        let clock = block
            .constraints
            .clocks
            .values_mut()
            .next()
            .ok_or("clock")?;
        clock.latency.source.min.rise = 6.0;
        clock.latency.source.max.rise = 8.0;
        clock.latency.network.min.rise = 2.0;
        clock.latency.network.max.rise = 3.0;
        let model = extract_block(&block, grid.clone(), Default::default())?;
        for analysis in [Analysis::Min, Analysis::Max] {
            assert_eq!(
                model.view(analysis).liberty,
                baseline.view(analysis).liberty
            );
        }
        assert_eq!(
            model.summary.hidden_checks.len(),
            baseline.summary.hidden_checks.len()
        );
        if fixture.top() == "reg_to_reg" {
            assert!(!model.summary.hidden_checks.is_empty());
        }
        let (early, late) = match propagation {
            ClockPropagation::Ideal => (6.0 + 2.0, 8.0 + 3.0),
            ClockPropagation::Propagated => (6.0, 8.0),
        };
        for (check, before) in model
            .summary
            .hidden_checks
            .iter()
            .zip(&baseline.summary.hidden_checks)
        {
            let (launch, capture) = match check.analysis {
                Analysis::Max => (late, early),
                Analysis::Min => (early, late),
            };
            assert_eq!(check.endpoint, before.endpoint);
            assert!((check.arrival_ps - before.arrival_ps - launch).abs() < 1e-9);
            assert!((check.required_ps - before.required_ps - capture).abs() < 1e-9);
        }
    }
    Ok(())
}

#[test]
fn repeated_runs_are_byte_identical() -> R<()> {
    let library = library()?;
    for fixture in [&fixtures::ALL[1], &fixtures::ALL[2], &fixtures::RC_PIPELINE] {
        let block = block(fixture, &library)?;
        let (slews, loads): (&[f64], &[f64]) =
            if fixture.parasitics || fixture.top() == "reg_to_reg" {
                (
                    &SEQ_SLEWS,
                    if fixture.parasitics {
                        &RC_LOADS
                    } else {
                        &REG_LOADS
                    },
                )
            } else {
                (&COMB_SLEWS, &COMB_LOADS)
            };
        let first = extract_block(&block, axes(slews, loads), Default::default())?;
        let second = extract_block(&block, axes(slews, loads), Default::default())?;
        assert_eq!(
            first
                .views
                .iter()
                .map(|view| view.liberty.as_str())
                .collect::<Vec<_>>(),
            second
                .views
                .iter()
                .map(|view| view.liberty.as_str())
                .collect::<Vec<_>>()
        );
        assert_eq!(first.summary.to_json(), second.summary.to_json());
    }
    Ok(())
}

#[test]
fn opensta_reads_and_times_the_model() -> R<()> {
    let Some(sta) = chronos_harness::opensta::OpenSta::discover()? else {
        eprintln!("skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to time the model with the oracle");
        return Ok(());
    };
    let library = library()?;
    let case = &COMB_CASE;
    let block = block(&case.fixture, &library)?;
    let model = extract_block(&block, axes(case.slews, case.loads), Default::default())?;
    let driven = driven(case, &block, 20.0, "sum", 8.0);
    let dir = std::env::temp_dir().join(format!("chronos-macro-opensta-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let view = dir.join(model.view(Analysis::Max).file_name());
    std::fs::write(&view, &model.view(Analysis::Max).liberty)?;
    let verilog = dir.join("parent_comb.v");
    std::fs::write(&verilog, case.parent)?;
    let sdc = dir.join("parent_comb.sdc");
    let mut text = String::from("create_clock -name vclk -period 100 -waveform {0 50}\n");
    for (port, slew) in &driven.slews {
        text.push_str(&format!("set_input_transition {slew} [get_ports {port}]\nset_input_delay {} -clock vclk [get_ports {port}]\n", block.constraints.inputs[&block_port(case, port)].arrival_max));
    }
    for (port, load) in &driven.loads {
        text.push_str(&format!("set_load -pin_load {load} [get_ports {port}]\nset_output_delay 60 -clock vclk [get_ports {port}]\nset_output_delay -min 20 -clock vclk [get_ports {port}]\n"));
    }
    std::fs::write(&sdc, text)?;
    let run = chronos_harness::opensta::StaRun::new("parent_comb")
        .liberty(&view)
        .verilog(&verilog)
        .sdc(&sdc)
        .digits(6);
    let oracle = sta.report(&run)?;
    let source = parse_verilog(case.parent)?;
    let parent = link(&source.modules[0], &model.view(Analysis::Max).library)?;
    let result = time(&parent, &parent_constraints(case, &block, &driven), None)?;
    let report = chronos_harness::report::TimingReport::from_sta(
        "parent_comb",
        &parent_constraints(case, &block, &driven),
        &result,
    );
    let differences = chronos_harness::compare::compare(
        &report,
        &oracle.report,
        chronos_harness::compare::Tolerance { ps: 1e-3, ff: 1e-3 },
    );
    eprintln!(
        "OpenSTA beside chronos on the max view of comb_mux_adder: {}",
        differences
    );
    assert!(differences.is_empty(), "{differences}");
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}
