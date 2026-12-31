//! Black-box Liberty models of the fixtures, from `chronos::timing_model`:
//! what the views state, a parent of two parallel instances against the flat
//! equivalent on every grid point, the error off the grid and under unequal
//! slews, the hidden checks of `rc_pipeline` under a swept `tap` load, the
//! recovery and removal tables of the reset port of `async_reset`, designs
//! of the harness's own whose reset reaches an output through a `clear` or
//! a `preset` arc, with the cells the shared library lacks written here,
//! what is refused, byte-identical repeats, and a live OpenSTA read-and-time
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

/// A fixture a model is of, or the name of a design of the harness's own,
/// and the Verilog of a parent with two parallel instances of it and of its
/// flat equivalent, where every internal net and instance of a copy carries
/// the prefix `u<k>_`.
struct Case {
    /// The top module: the fixture of that name under `fixtures/`, or a
    /// design the test builds itself.
    top: &'static str,
    slews: &'static [f64],
    loads: &'static [f64],
    parent: &'static str,
    flat: &'static str,
    /// The ports of the parent that no instance owns: the shared clock.
    shared: &'static [&'static str],
}

/// The fixture a model of a `Case` is of.
fn fixture(case: &Case) -> R<&'static Fixture> {
    fixtures::by_name(case.top).ok_or_else(|| format!("no fixture {:?}", case.top).into())
}

const COMB_CASE: Case = Case {
    top: "comb_mux_adder",
    slews: &COMB_SLEWS,
    loads: &COMB_LOADS,
    parent: "module parent_comb (a0, b0, sel0, ci0, a1, b1, sel1, ci1, sum0, cout0, sum1, cout1);\n  input a0, b0, sel0, ci0, a1, b1, sel1, ci1;\n  output sum0, cout0, sum1, cout1;\n  comb_mux_adder u0 (.a(a0), .b(b0), .sel(sel0), .ci(ci0), .sum(sum0), .cout(cout0));\n  comb_mux_adder u1 (.a(a1), .b(b1), .sel(sel1), .ci(ci1), .sum(sum1), .cout(cout1));\nendmodule\n",
    flat: "module flat_comb (a0, b0, sel0, ci0, a1, b1, sel1, ci1, sum0, cout0, sum1, cout1);\n  input a0, b0, sel0, ci0, a1, b1, sel1, ci1;\n  output sum0, cout0, sum1, cout1;\n  wire u0_m, u0_n, u0_n1, u0_p, u0_q, u1_m, u1_n, u1_n1, u1_p, u1_q;\n  MUX2 u0_umux (.A(a0), .B(b0), .S(sel0), .Z(u0_m));\n  BUF u0_ubuf (.A(u0_m), .Z(u0_n));\n  NAND2 u0_un1 (.A(u0_n), .B(ci0), .ZN(u0_n1));\n  NAND2 u0_up (.A(u0_n), .B(u0_n1), .ZN(u0_p));\n  NAND2 u0_uq (.A(ci0), .B(u0_n1), .ZN(u0_q));\n  NAND2 u0_usum (.A(u0_p), .B(u0_q), .ZN(sum0));\n  NAND2 u0_uc (.A(u0_n1), .B(u0_n1), .ZN(cout0));\n  MUX2 u1_umux (.A(a1), .B(b1), .S(sel1), .Z(u1_m));\n  BUF u1_ubuf (.A(u1_m), .Z(u1_n));\n  NAND2 u1_un1 (.A(u1_n), .B(ci1), .ZN(u1_n1));\n  NAND2 u1_up (.A(u1_n), .B(u1_n1), .ZN(u1_p));\n  NAND2 u1_uq (.A(ci1), .B(u1_n1), .ZN(u1_q));\n  NAND2 u1_usum (.A(u1_p), .B(u1_q), .ZN(sum1));\n  NAND2 u1_uc (.A(u1_n1), .B(u1_n1), .ZN(cout1));\nendmodule\n",
    shared: &[],
};

const REG_CASE: Case = Case {
    top: "reg_to_reg",
    slews: &SEQ_SLEWS,
    loads: &REG_LOADS,
    parent: "module parent_reg (clk, din0, din1, dout0, dout1);\n  input clk, din0, din1;\n  output dout0, dout1;\n  reg_to_reg u0 (.clk(clk), .din(din0), .dout(dout0));\n  reg_to_reg u1 (.clk(clk), .din(din1), .dout(dout1));\nendmodule\n",
    flat: "module flat_reg (clk, din0, din1, dout0, dout1);\n  input clk, din0, din1;\n  output dout0, dout1;\n  wire u0_clk1, u0_clk2, u0_q1, u0_n1, u0_n2, u1_clk1, u1_clk2, u1_q1, u1_n1, u1_n2;\n  BUF u0_ckbuf1 (.A(clk), .Z(u0_clk1));\n  BUF u0_ckbuf2 (.A(clk), .Z(u0_clk2));\n  DFF u0_ff1 (.CK(u0_clk1), .D(din0), .Q(u0_q1));\n  INV u0_u1 (.A(u0_q1), .ZN(u0_n1));\n  BUF u0_ubuf (.A(u0_n1), .Z(u0_n2));\n  DFF u0_ff2 (.CK(u0_clk2), .D(u0_n2), .Q(dout0));\n  BUF u1_ckbuf1 (.A(clk), .Z(u1_clk1));\n  BUF u1_ckbuf2 (.A(clk), .Z(u1_clk2));\n  DFF u1_ff1 (.CK(u1_clk1), .D(din1), .Q(u1_q1));\n  INV u1_u1 (.A(u1_q1), .ZN(u1_n1));\n  BUF u1_ubuf (.A(u1_n1), .Z(u1_n2));\n  DFF u1_ff2 (.CK(u1_clk2), .D(u1_n2), .Q(dout1));\nendmodule\n",
    shared: &["clk"],
};

const RC_CASE: Case = Case {
    top: "rc_pipeline",
    slews: &SEQ_SLEWS,
    loads: &RC_LOADS,
    parent: "module parent_rc (clk, din0, din1, dout0, dout1, tap0, tap1);\n  input clk, din0, din1;\n  output dout0, dout1, tap0, tap1;\n  rc_pipeline u0 (.clk(clk), .din(din0), .dout(dout0), .tap(tap0));\n  rc_pipeline u1 (.clk(clk), .din(din1), .dout(dout1), .tap(tap1));\nendmodule\n",
    flat: "module flat_rc (clk, din0, din1, dout0, dout1, tap0, tap1);\n  input clk, din0, din1;\n  output dout0, dout1, tap0, tap1;\n  wire u0_ck, u0_n1, u1_ck, u1_n1;\n  BUF u0_ckbuf (.A(clk), .Z(u0_ck));\n  DFF u0_ff1 (.CK(u0_ck), .D(din0), .Q(tap0));\n  INV u0_u1 (.A(tap0), .ZN(u0_n1));\n  DFF u0_ff2 (.CK(u0_ck), .D(u0_n1), .Q(dout0));\n  BUF u1_ckbuf (.A(clk), .Z(u1_ck));\n  DFF u1_ff1 (.CK(u1_ck), .D(din1), .Q(tap1));\n  INV u1_u1 (.A(tap1), .ZN(u1_n1));\n  DFF u1_ff2 (.CK(u1_ck), .D(u1_n1), .Q(dout1));\nendmodule\n",
    shared: &["clk"],
};

/// The reset fixture: `rn` reaches the reset pin of `ff1`, for its recovery
/// and removal checks, and the data pin of `ff2` through the clear arc, on
/// its falling edge alone.
const ASYNC_CASE: Case = Case {
    top: "async_reset",
    slews: &SEQ_SLEWS,
    loads: &REG_LOADS,
    parent: "module parent_async (clk, rn0, din0, dout0, rn1, din1, dout1);\n  input clk, rn0, din0, rn1, din1;\n  output dout0, dout1;\n  async_reset u0 (.clk(clk), .rn(rn0), .din(din0), .dout(dout0));\n  async_reset u1 (.clk(clk), .rn(rn1), .din(din1), .dout(dout1));\nendmodule\n",
    flat: "module flat_async (clk, rn0, din0, dout0, rn1, din1, dout1);\n  input clk, rn0, din0, rn1, din1;\n  output dout0, dout1;\n  wire u0_clk1, u0_clk2, u0_rn1, u0_dq, u1_clk1, u1_clk2, u1_rn1, u1_dq;\n  BUF u0_ckbuf (.A(clk), .Z(u0_clk1));\n  BUF u0_ckbuf2 (.A(clk), .Z(u0_clk2));\n  BUF u0_rnbuf (.A(rn0), .Z(u0_rn1));\n  DFFRN u0_ff1 (.CK(u0_clk1), .D(din0), .RN(u0_rn1), .Q(u0_dq));\n  DFF u0_ff2 (.CK(u0_clk2), .D(u0_dq), .Q(dout0));\n  BUF u1_ckbuf (.A(clk), .Z(u1_clk1));\n  BUF u1_ckbuf2 (.A(clk), .Z(u1_clk2));\n  BUF u1_rnbuf (.A(rn1), .Z(u1_rn1));\n  DFFRN u1_ff1 (.CK(u1_clk1), .D(din1), .RN(u1_rn1), .Q(u1_dq));\n  DFF u1_ff2 (.CK(u1_clk2), .D(u1_dq), .Q(dout1));\nendmodule\n",
    shared: &["clk"],
};

/// The name of the module the parent Verilog of `case` declares, which is the
/// design to link. It need not be `parent_` and the name of the block.
fn parent_top(case: &Case) -> R<&'static str> {
    let source = parse_verilog(case.parent)?;
    Ok(source.modules.first().ok_or("no parent module")?.name)
}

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
                transition_rise: *slew,
                transition_fall: *slew,
                driving_cell: Default::default(),
                reference: given.reference.clone(),
            },
        );
    }
    for (port, load) in &driven.loads {
        let given = &block.constraints.outputs[&block_port(case, port)];
        constraints.outputs.insert(
            port.clone(),
            OutputConstraint {
                pin_load: *load,
                ..given.clone()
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
        // start where the boundary path starts are its reference, the paths
        // to the outputs apart, which are compared above.
        for here in result
            .paths
            .iter()
            .filter(|path| path.analysis == analysis && !outputs.contains(&&path.endpoint))
        {
            let start = &here.startpoint;
            let Some(worst) = flat_result
                .paths
                .iter()
                .filter(|path| {
                    path.analysis == analysis
                        && &path.startpoint == start
                        && !outputs.contains(&&path.endpoint)
                })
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
                data.reference = InputReference::clock("clk", -1000.0, 1000.0);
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
    for case in [&COMB_CASE, &REG_CASE, &RC_CASE, &ASYNC_CASE] {
        let block = block(fixture(case)?, &library)?;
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
        eprintln!("{} on the grid: {}", case.top, errors.text());
        assert!(errors.checks > 0);
        assert!(
            errors.within(EXACT),
            "{} on the grid: {}",
            case.top,
            errors.text()
        );
    }
    Ok(())
}

#[test]
fn late_view_fails_the_min_comparison() -> R<()> {
    let library = library()?;
    let case = &COMB_CASE;
    let block = block(fixture(case)?, &library)?;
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
        let block = block(fixture(case)?, &library)?;
        let model = extract_block(&block, axes(case.slews, case.loads), Default::default())?;
        let driven = if case.shared.is_empty() {
            driven(case, &block, slew, output, load)
        } else {
            driven_clocked(case, &block, slew, slew, output, load)
        };
        let errors = compare(case, &block, &model, &driven, false)?;
        eprintln!(
            "{} off the grid (slew {slew} ps, {output} at {load} fF): {}",
            case.top,
            errors.text()
        );
        assert!(
            errors.within(OFF_GRID[at]),
            "{} off the grid: {}",
            case.top,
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
    let block = block(fixture(case)?, &library)?;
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
fn a_parent_derates_a_nominal_macro_arc_once() -> R<()> {
    let library = library()?;
    let wire = spef::parse(include_str!("../../fixtures/reg_to_reg/derates/wire.spef"))?;
    let parent = parse_verilog("module top (input a, output z); leaf m (.a(a), .z(z)); endmodule")?;
    let sdc = "create_clock -name v -period 100
               set_input_transition 20 [get_ports a]
               set_input_delay 0 -clock v [get_ports a]
               set_load -pin_load 2 [get_ports z]
               set_output_delay 0 -clock v [get_ports z]
               set_timing_derate -early -data -cell_delay 0.9
               set_timing_derate -late -data -cell_delay 1.1";
    for (cells, spef) in [
        ("BUF u (.A(a), .Z(z));", None),
        (
            "wire n1; INV u1 (.A(a), .ZN(n1)); BUF ubuf (.A(n1), .Z(z));",
            Some(&wire),
        ),
    ] {
        let text = format!("module leaf (input a, output z); {cells} endmodule");
        let source = parse_verilog(&text)?;
        let flat = link(&source.modules[0], &library)?;
        let mut constraints = TimingConstraints::try_from(&sdc::parse(sdc, &flat, &library)?)?;
        let model = |constraints: &TimingConstraints| {
            extract(&MacroRequest {
                netlist: &flat,
                library: &library,
                constraints,
                spef,
                axes: axes(&[10.0, 20.0], &[2.0, 4.0]),
                reference_loads_ff: Default::default(),
            })
        };
        if spef.is_some() {
            // The parent has one cell arc in place of two cells and a wire.
            assert_eq!(model(&constraints), Err(ModelError::TimingDerate));
            constraints.derate.early.data.net = 0.9;
            constraints.derate.late.data.net = 1.1;
        }
        // A factor stated on one object of the block has no place in a model.
        let mut named = constraints.clone();
        named.derate.instances.insert(0, Default::default());
        assert_eq!(model(&named), Err(ModelError::TimingDerate));
        named.derate = sdc::parse(
            "set_timing_derate -late 1.2 [get_lib_cells chronos_test_stdcells/BUF]",
            &flat,
            &library,
        )?
        .derate;
        assert_eq!(model(&named), Err(ModelError::TimingDerate));
        let model = model(&constraints)?;
        let flat_timing = time(&flat, &constraints, spef)?;
        for (analysis, factor) in [(Analysis::Min, 0.9), (Analysis::Max, 1.1)] {
            let netlist = link(&parent.modules[0], &model.view(analysis).library)?;
            let timing = time(&netlist, &constraints, None)?;
            let modeled = path(&timing, "z", analysis).unwrap();
            let flat = path(&flat_timing, "z", analysis).unwrap();
            if spef.is_none() {
                assert!((modeled.arrival - 21.2 * factor).abs() < 1e-9);
            }
            assert!((modeled.arrival - flat.arrival).abs() < 1e-9);
            assert!((modeled.slack - flat.slack).abs() < 1e-9);
        }
    }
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
    // A clock-to-output or setup table folds internal clock and data delays together.
    let sequential = block_with(
        &fixtures::ALL[2],
        &library,
        fixtures::root().join("reg_to_reg/derates/clock_cell.sdc"),
    )?;
    assert_eq!(extract_with(&sequential), Err(ModelError::TimingDerate));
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
    // A generated clock is a second clock.
    let generated = format!(
        "{}\ncreate_generated_clock -name gclk -source [get_ports clk] -divide_by 2 [get_pins ckbuf1/Z]\n",
        read(fixtures::ALL[2].sdc())?
    );
    std::fs::write(&path, generated)?;
    let generated = block_with(&fixtures::ALL[2], &library, &path)?;
    assert_eq!(
        extract_with(&generated),
        Err(ModelError::Clocks {
            found: vec!["clk".to_owned(), "gclk".to_owned()]
        })
    );
    // Each unsupported group names its pin and its original Liberty type.
    for (name, kind) in [
        ("three_state_rise", TimingType::ThreeStateRise),
        ("three_state_enable", TimingType::ThreeStateEnable),
        ("three_state_disable", TimingType::ThreeStateDisable),
        ("non_seq_setup_rising", TimingType::NonSeqSetupRising),
        ("non_seq_hold_rising", TimingType::NonSeqHoldRising),
    ] {
        let cells = read(fixtures::cells())?.replacen(
            "timing_type : combinational;",
            &format!("timing_type : {name};"),
            1,
        );
        let library = Library::from_ast(&parse_library(&cells)?)?;
        let chained = block(&fixtures::ALL[0], &library)?;
        assert_eq!(
            extract_with(&chained),
            Err(ModelError::UnhandledArc {
                pin: "u1/ZN".to_owned(),
                timing_type: Some(kind)
            })
        );
    }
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
                    transition_rise: 20.0,
                    transition_fall: 20.0,
                    driving_cell: Default::default(),
                    reference: InputReference::Unclocked { min: 0.0, max: 0.0 },
                },
            ),
            (
                "d".to_owned(),
                InputConstraint {
                    transition_rise: 20.0,
                    transition_fall: 20.0,
                    driving_cell: Default::default(),
                    reference: InputReference::Unclocked { min: 0.0, max: 0.0 },
                },
            ),
        ]
        .into(),
        outputs: [("q".to_owned(), OutputConstraint::new("clk", 1.0, 5.0, 1.0))].into(),
        wire_caps: Default::default(),
        clock_groups: Vec::new(),
        interclock_uncertainty: Default::default(),
        exceptions: Vec::new(),
        derate: Default::default(),
        disabled: Vec::new(),
        case_values: Vec::new(),
        clock_gating: Default::default(),
        drive_limits: Default::default(),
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

/// A block of the harness's own: the Verilog of its top module and its SDC
/// text, linked against `library`.
fn inline_block<'a>(library: &'a Library, verilog: &str, sdc: &str) -> R<Block<'a>> {
    let design = parse_verilog(verilog)?;
    let netlist = link(&design.modules[0], library)?;
    let constraints = TimingConstraints::try_from(&sdc::parse(sdc, &netlist, library)?)?;
    Ok(Block {
        library,
        netlist,
        constraints,
        spef: None,
    })
}

/// The shared library with `cells` added before its `DFF`: the flip-flops
/// [`async_flop`] writes.
fn library_with(cells: &str) -> R<Library> {
    let before =
        "  /* Positive-edge-triggered D flip-flop. Q = D sampled on the rising edge of CK.";
    let text = read(fixtures::cells())?.replacen(before, &format!("{cells}{before}"), 1);
    Ok(Library::from_ast(&parse_library(&text)?)?)
}

/// What the asynchronous pin of a flip-flop does.
#[derive(Clone, Copy)]
enum Kind {
    /// Asserted, it drives `Q` low.
    Clear,
    /// Asserted, it drives `Q` high.
    Preset,
}

/// A flip-flop of the shared library's `DFF` with the asynchronous pins
/// `pins`, each with its name, what it does ([`Kind`]) and whether it is
/// active low: the cells `fixtures/chronos_test_stdcells.lib` lacks. Its
/// clock-to-output arc and its data checks are those of `DFF`, and the
/// checks and the arc of each pin those of `DFFRN`, on the edge of the pin
/// that asserts or releases it: recovery constrains the edge that releases
/// the pin and removal the edge that asserts it, and the arc is launched by
/// the edge that asserts it. With `rn` the transition at the pin, `ck` that
/// at `CK` and `c` the load at `Q`, recovery is `9 + 0.20 rn + 0.05 ck`,
/// removal `4 + 0.10 rn + 0.05 ck`, and the arc `16 + 0.30 rn + 0.6 c` with
/// the transition every cell has.
fn async_flop(cell: &str, pins: &[(Kind, &str, bool)]) -> String {
    let table = |name: &str, template: &str, index_2: &str, rows: &str| {
        format!(
            "        {name} ( {template} ) {{\n          index_1 ( \"5.0, 50.0\" );\n          \
             index_2 ( \"{index_2}\" );\n          values ( {rows} );\n        }}\n"
        )
    };
    let delay = |name: &str, rows: &str| table(name, "delay_2x2", "1.0, 20.0", rows);
    let constraint = |name: &str, rows: &str| table(name, "constraint_2x2", "5.0, 50.0", rows);
    let check = |timing_type: &str, tables: &[(&str, &str)]| {
        let tables: String = tables
            .iter()
            .map(|(name, rows)| constraint(name, rows))
            .collect();
        format!(
            "      timing () {{\n        related_pin : \"CK\";\n        timing_type : \"{timing_type}\";\n{tables}      }}\n"
        )
    };
    let (transition, ck_to_q, ck_to_q_fall) = (
        "\"11.5, 21.0\", \"20.5, 30.0\"",
        "\"27.1, 38.5\", \"40.6, 52.0\"",
        "\"24.1, 35.5\", \"37.6, 49.0\"",
    );
    let (recovery, removal, arc) = (
        "\"10.25, 19.25\", \"12.50, 21.50\"",
        "\"4.75, 9.25\", \"7.00, 11.50\"",
        "\"18.1, 29.5\", \"31.6, 43.0\"",
    );
    let mut attributes = String::new();
    let mut pin_groups = String::new();
    let mut arcs = String::new();
    let (mut clears, mut presets) = (false, false);
    for &(kind, name, active_low) in pins {
        let (asserts, releases) = if active_low {
            ("fall", "rise")
        } else {
            ("rise", "fall")
        };
        let attribute = match kind {
            Kind::Clear => {
                clears = true;
                "clear"
            }
            Kind::Preset => {
                presets = true;
                "preset"
            }
        };
        attributes.push_str(&format!(
            "      {attribute} : \"{name}{}\";\n",
            if active_low { "'" } else { "" }
        ));
        pin_groups.push_str(&format!(
            "    pin ({name}) {{\n      direction : \"input\";\n      capacitance : 2.0;\n{}{}    }}\n",
            check(
                "recovery_rising",
                &[(&format!("{releases}_constraint"), recovery)]
            ),
            check("removal_rising", &[(&format!("{asserts}_constraint"), removal)]),
        ));
        // The arc drives Q low for a clear and high for a preset, from the
        // edge that asserts the pin: positive_unate where that is the edge
        // driven, negative_unate where it is the other one.
        let (timing_type, driven, cell_table) = match kind {
            Kind::Clear => ("clear", "fall", "cell_fall"),
            Kind::Preset => ("preset", "rise", "cell_rise"),
        };
        let sense = if asserts == driven {
            "positive_unate"
        } else {
            "negative_unate"
        };
        arcs.push_str(&format!(
            "      timing () {{\n        related_pin : \"{name}\";\n        timing_sense : \"{sense}\";\n        timing_type : \"{timing_type}\";\n{}{}      }}\n",
            delay(cell_table, arc),
            delay(&format!("{driven}_transition"), transition),
        ));
    }
    if clears && presets {
        attributes.push_str("      clear_preset_var1 : \"X\";\n");
    }
    format!(
        "  cell ({cell}) {{\n    area : 7.0;\n    ff ( IQ, IQN ) {{\n      clocked_on : \"CK\";\n      next_state : \"D\";\n{attributes}    }}\n    \
         pin ( CK ) {{\n      direction : \"input\";\n      clock : true;\n      capacitance : 1.5;\n    }}\n    \
         pin ( D ) {{\n      direction : \"input\";\n      capacitance : 2.0;\n{}{}    }}\n{pin_groups}    \
         pin ( Q ) {{\n      direction : \"output\";\n      function : \"IQ\";\n      \
         timing () {{\n        related_pin : \"CK\";\n        timing_sense : \"non_unate\";\n        timing_type : \"rising_edge\";\n{}{}{}{}      }}\n{arcs}    }}\n  }}\n",
        check(
            "setup_rising",
            &[
                ("rise_constraint", "\"9.25, 20.5\", \"9.25, 20.5\""),
                ("fall_constraint", "\"7.0, 16.0\", \"7.0, 16.0\""),
            ]
        ),
        check(
            "hold_rising",
            &[
                ("rise_constraint", "\"3.5, 8.0\", \"3.5, 8.0\""),
                ("fall_constraint", "\"2.5, 7.0\", \"2.5, 7.0\""),
            ]
        ),
        delay("cell_rise", ck_to_q),
        delay("cell_fall", ck_to_q_fall),
        delay("rise_transition", transition),
        delay("fall_transition", transition),
    )
}

/// The constraints of a design with a clock `clk` behind a buffer `clk1`,
/// a data input `din` and the reset inputs `resets`, each behind a buffer
/// `<reset>1` of its own and driving `dout`: those of the `async_reset`
/// fixture, so that a reset is released late and asserted early.
fn reset_sdc(resets: &[&str]) -> String {
    let ports = resets.join(" ");
    let wires: String = resets.iter().map(|reset| format!("{reset}1 ")).collect();
    let resets = if resets.is_empty() {
        String::new()
    } else {
        format!(
            "set_input_transition 20 [get_ports {{{ports}}}]\n\
             set_input_delay 90 -clock clk [get_ports {{{ports}}}]\n\
             set_input_delay -min 5 -clock clk [get_ports {{{ports}}}]\n\
             set_load 2 [get_nets {{{wires}}}]\n"
        )
    };
    format!(
        "create_clock -name clk -period 100 -waveform {{0 50}} [get_ports clk]\n\
         set_propagated_clock [get_clocks clk]\n\
         set_input_transition 20 [get_ports {{clk din}}]\n\
         set_input_delay 50 -clock clk [get_ports din]\n\
         {resets}\
         set_load 3 [get_nets clk1]\n\
         set_load -pin_load 10 [get_ports dout]\n\
         set_load 2 [get_nets dout]\n\
         set_output_delay 10 -clock clk [get_ports dout]\n\
         set_output_delay -min 20 -clock clk [get_ports dout]\n"
    )
}

/// The design `top`: a flip-flop of `cell` clocked through a buffer, its
/// asynchronous pin `pin` reached from the input port `port` of each pair
/// of `pins` through a buffer of its own, taking `din` and driving `dout`
/// from its `Q`.
fn reset_design(top: &str, cell: &str, pins: &[(&str, &str)]) -> String {
    let ports: Vec<&str> = pins.iter().map(|(port, _)| *port).collect();
    let buffers: String = pins
        .iter()
        .map(|(port, _)| format!("  BUF {port}buf (.A({port}), .Z({port}1));\n"))
        .collect();
    let connections: String = pins
        .iter()
        .map(|(port, pin)| format!(".{pin}({port}1), "))
        .collect();
    format!(
        "module {top} (clk, {ports}, din, dout);\n  input clk, {ports}, din;\n  output dout;\n  \
         wire clk1{wires};\n  BUF ckbuf (.A(clk), .Z(clk1));\n{buffers}  \
         {cell} ff1 (.CK(clk1), .D(din), {connections}.Q(dout));\nendmodule\n",
        ports = ports.join(", "),
        wires = ports
            .iter()
            .map(|port| format!(", {port}1"))
            .collect::<String>(),
    )
}

/// The `Case` of the design [`reset_design`] writes for `top`, `cell` and
/// `pins`: a parent of two instances of it and the flat equivalent.
fn reset_case(
    top: &'static str,
    cell: &'static str,
    pins: &'static [(&'static str, &'static str)],
) -> Case {
    let leak = |text: String| Box::leak(text.into_boxed_str());
    let ports: Vec<&str> = pins.iter().map(|(port, _)| *port).collect();
    let copies = |suffix: &str| -> String {
        let ports: Vec<String> = ports.iter().map(|port| format!("{port}{suffix}")).collect();
        ports.join(", ")
    };
    // An instance of the parent connects the ports of the block; a copy of
    // the flat netlist, below, the pins of the cell.
    let instance = |copy: usize| {
        let connections: String = pins
            .iter()
            .map(|(port, _)| format!(".{port}({port}{copy}), "))
            .collect();
        format!("  {top} u{copy} (.clk(clk), {connections}.din(din{copy}), .dout(dout{copy}));\n")
    };
    let parent = format!(
        "module parent_{top} (clk, {inputs}, {din}, dout0, dout1);\n  input clk, {inputs}, {din};\n  output dout0, dout1;\n{instances}endmodule\n",
        inputs = format!("{}, {}", copies("0"), copies("1")),
        din = "din0, din1",
        instances = instance(0) + &instance(1),
    );
    let copy = |prefix: &str, suffix: &str| -> String {
        let buffers: String = pins
            .iter()
            .map(|(port, _)| {
                format!("  BUF {prefix}{port}buf (.A({port}{suffix}), .Z({prefix}{port}1));\n")
            })
            .collect();
        let connections: String = pins
            .iter()
            .map(|(port, pin)| format!(".{pin}({prefix}{port}1), "))
            .collect();
        format!(
            "  BUF {prefix}ckbuf (.A(clk), .Z({prefix}clk1));\n{buffers}  {cell} {prefix}ff1 (.CK({prefix}clk1), .D(din{suffix}), {connections}.Q(dout{suffix}));\n",
        )
    };
    let mut nets: Vec<String> = vec!["clk1".to_owned()];
    nets.extend(ports.iter().map(|port| format!("{port}1")));
    let wires: Vec<String> = ["u0_", "u1_"]
        .iter()
        .flat_map(|prefix| nets.iter().map(move |net| format!("{prefix}{net}")))
        .collect();
    let wires = wires.join(", ");
    let flat = format!(
        "module flat_{top} (clk, {inputs}, {din}, dout0, dout1);\n  input clk, {inputs}, {din};\n  output dout0, dout1;\n  wire {wires};\n{copies}endmodule\n",
        inputs = format!("{}, {}", copies("0"), copies("1")),
        din = "din0, din1",
        copies = copy("u0_", "0") + &copy("u1_", "1"),
    );
    Case {
        top,
        slews: &SEQ_SLEWS,
        loads: &REG_LOADS,
        parent: leak(parent),
        flat: leak(flat),
        shared: &["clk"],
    }
}

#[track_caller]
fn near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{actual} is not {expected}"
    );
}

/// The value at (clock slew `clock`, data slew `data`) of the constraint
/// table `name` of the arc of `timing_type` on `pin`, in the late view.
fn constraint_at(
    model: &MacroModel,
    pin: &str,
    timing_type: TimingType,
    name: &str,
    clock: f64,
    data: f64,
) -> f64 {
    let arc = model
        .view(Analysis::Max)
        .library
        .cell(&model.cell)
        .unwrap()
        .pin(pin)
        .unwrap()
        .timing
        .iter()
        .find(|arc| arc.timing_type == Some(timing_type))
        .unwrap();
    let table = match name {
        "rise_constraint" => arc.rise_constraint.as_ref(),
        _ => arc.fall_constraint.as_ref(),
    }
    .unwrap();
    let chronos::liberty::Table::Two { table, .. } = table else {
        panic!("two axes");
    };
    table.eval(clock, data)
}

#[test]
fn the_reset_port_states_recovery_and_removal_each_on_its_own() -> R<()> {
    let library = library()?;
    let block = block(&fixtures::ALL[3], &library)?;
    let model = extract_block(&block, axes(&SEQ_SLEWS, &REG_LOADS), Default::default())?;
    for view in &model.views {
        let cell = view.library.cell("async_reset").unwrap();
        let rn = cell.pin("rn").unwrap();
        // The reset port states no setup or hold group of its own: its late
        // and early checks are recovery and removal, on the edge each is on.
        // The falling edge of rn reaches ff2/D through the clear arc alone,
        // so the removal group has its fall table alone and the recovery
        // group its rise table for ff1/RN and its fall table for ff2/D.
        assert_eq!(
            rn.timing
                .iter()
                .map(|group| (
                    group.timing_type,
                    group.rise_constraint.is_some(),
                    group.fall_constraint.is_some()
                ))
                .collect::<Vec<_>>(),
            [
                (Some(TimingType::RecoveryRising), true, true),
                (Some(TimingType::RemovalRising), false, true),
            ],
            "{} view",
            view.analysis
        );
        assert!(rn
            .timing
            .iter()
            .all(|group| group.related_pin.as_deref() == Some("clk")));
        assert!(cell.pin("din").unwrap().timing.iter().all(|group| matches!(
            group.timing_type,
            Some(TimingType::SetupRising | TimingType::HoldRising)
        )));
        // At 20 ps at both ports, from the fixture's README: the recovery
        // time of ff1/RN is 13.0125 ps and its removal time 6.4125 ps, each
        // behind the 22.4 ps of the reset buffer and ahead of the 22.7 ps of
        // the clock tree; the setup of ff2/D through the clear arc is 9.05 ps
        // behind 45.6 ps, and its hold 3.52 ps. The worst slack at rn is the
        // setup's, -21.95 ps against -2.7125 ps, so the recovery table is
        // read here on its own, and the removal table holds the removal time
        // alone, the hold through the arc being the looser check.
        near(
            constraint_at(
                &model,
                "rn",
                TimingType::RecoveryRising,
                "rise_constraint",
                20.0,
                20.0,
            ),
            12.7125,
        );
        near(
            constraint_at(
                &model,
                "rn",
                TimingType::RecoveryRising,
                "fall_constraint",
                20.0,
                20.0,
            ),
            31.95,
        );
        near(
            constraint_at(
                &model,
                "rn",
                TimingType::RemovalRising,
                "fall_constraint",
                20.0,
                20.0,
            ),
            6.7125,
        );
        near(
            constraint_at(
                &model,
                "din",
                TimingType::SetupRising,
                "rise_constraint",
                20.0,
                20.0,
            ),
            -9.7,
        );
    }
    // The summary names the hidden checks with their own types.
    let checks: Vec<(&str, TimingType, Analysis)> = model
        .summary
        .hidden_checks
        .iter()
        .map(|check| (check.endpoint.as_str(), check.check, check.analysis))
        .collect();
    assert_eq!(
        checks,
        [
            ("ff1/D", TimingType::HoldRising, Analysis::Min),
            ("ff1/D", TimingType::SetupRising, Analysis::Max),
            ("ff1/RN", TimingType::RemovalRising, Analysis::Min),
            ("ff1/RN", TimingType::RecoveryRising, Analysis::Max),
            ("ff2/D", TimingType::HoldRising, Analysis::Min),
            ("ff2/D", TimingType::SetupRising, Analysis::Max),
        ]
    );
    let rn = model
        .summary
        .inputs
        .iter()
        .find(|input| input.name == "rn")
        .unwrap();
    assert_eq!(
        rn.checks,
        [TimingType::RecoveryRising, TimingType::RemovalRising]
    );
    assert!(rn.combinational_outputs.is_empty());
    Ok(())
}

/// A reset reaching an output port through the arc of its register: the
/// design and its cell, the reset pins by port and pin, and for each the
/// arc the view states from its port, with its sense and the data edges of
/// the recovery and the removal group of the port.
struct ResetOut {
    top: &'static str,
    cell: &'static str,
    pins: &'static [(&'static str, &'static str)],
    /// Per pin: the `timing_type` of the arc, its sense, the data edge of
    /// the recovery group and that of the removal group.
    expected: &'static [(&'static str, &'static str, &'static str, &'static str)],
}

const RESET_OUTS: [ResetOut; 4] = [
    // An active-low clear: the `DFFRN` of the shared library.
    ResetOut {
        top: "reset_clear",
        cell: "DFFRN",
        pins: &[("rn", "RN")],
        expected: &[("clear", "positive_unate", "rise", "fall")],
    },
    // An active-low preset.
    ResetOut {
        top: "reset_preset",
        cell: "DFFSN",
        pins: &[("sn", "SN")],
        expected: &[("preset", "negative_unate", "rise", "fall")],
    },
    // An active-high clear.
    ResetOut {
        top: "reset_clear_high",
        cell: "DFFRP",
        pins: &[("rn", "RN")],
        expected: &[("clear", "negative_unate", "fall", "rise")],
    },
    // A register with both a clear and a preset pin, each from its own port.
    ResetOut {
        top: "reset_both",
        cell: "DFFRSN",
        pins: &[("rn", "RN"), ("sn", "SN")],
        expected: &[
            ("clear", "positive_unate", "rise", "fall"),
            ("preset", "negative_unate", "rise", "fall"),
        ],
    },
];

#[test]
fn a_reset_reaching_an_output_through_its_arc_drives_one_edge_alone() -> R<()> {
    let library = library_with(&format!(
        "{}{}{}",
        async_flop("DFFSN", &[(Kind::Preset, "SN", true)]),
        async_flop("DFFRP", &[(Kind::Clear, "RN", false)]),
        async_flop(
            "DFFRSN",
            &[(Kind::Clear, "RN", true), (Kind::Preset, "SN", true)]
        ),
    ))?;
    let sense = |name: &str| match name {
        "positive_unate" => TimingSense::PositiveUnate,
        _ => TimingSense::NegativeUnate,
    };
    let arc_type = |name: &str| match name {
        "clear" => TimingType::Clear,
        _ => TimingType::Preset,
    };
    for case in &RESET_OUTS {
        let ports: Vec<&str> = case.pins.iter().map(|(port, _)| *port).collect();
        let verilog = reset_design(case.top, case.cell, case.pins);
        let block = inline_block(&library, &verilog, &reset_sdc(&ports))?;
        let model = extract_block(&block, axes(&SEQ_SLEWS, &REG_LOADS), Default::default())?;
        let driven_case = reset_case(case.top, case.cell, case.pins);
        for view in &model.views {
            let cell = view.library.cell(case.top).ok_or("the cell of the block")?;
            // The clock-to-output arc of both edges, then one group per
            // reset pin, with the edge it drives alone.
            let dout = cell.pin("dout").unwrap();
            let stated: Vec<(Option<TimingType>, Option<TimingSense>)> = dout
                .timing
                .iter()
                .map(|group| (group.timing_type, group.timing_sense))
                .collect();
            let mut expected = vec![(Some(TimingType::RisingEdge), Some(TimingSense::NonUnate))];
            expected.extend(
                case.expected
                    .iter()
                    .map(|(arc, arc_sense, _, _)| (Some(arc_type(arc)), Some(sense(arc_sense)))),
            );
            assert_eq!(
                stated, expected,
                "{} in the {} view",
                case.top, view.analysis
            );
            for (index, ((port, _), (arc, _, _, _))) in
                case.pins.iter().zip(case.expected).enumerate()
            {
                let group = &dout.timing[1 + index];
                assert_eq!(group.related_pin.as_deref(), Some(*port));
                let falls = *arc == "clear";
                assert_eq!(
                    (
                        group.cell_rise.is_some(),
                        group.cell_fall.is_some(),
                        group.rise_transition.is_some(),
                        group.fall_transition.is_some()
                    ),
                    (!falls, falls, !falls, falls),
                    "{port} -> dout states the edge it drives alone"
                );
                // The port states the pin's recovery on the edge that
                // releases it and its removal on the edge that asserts it,
                // and nothing else.
                let pin = cell.pin(port).unwrap();
                let edge = |edge: &str| (edge == "rise", edge == "fall");
                let (recovery_rise, recovery_fall) = edge(case.expected[index].2);
                let (removal_rise, removal_fall) = edge(case.expected[index].3);
                assert_eq!(
                    pin.timing
                        .iter()
                        .map(|group| (
                            group.timing_type,
                            group.related_pin.as_deref(),
                            group.rise_constraint.is_some(),
                            group.fall_constraint.is_some()
                        ))
                        .collect::<Vec<_>>(),
                    [
                        (
                            Some(TimingType::RecoveryRising),
                            Some("clk"),
                            recovery_rise,
                            recovery_fall
                        ),
                        (
                            Some(TimingType::RemovalRising),
                            Some("clk"),
                            removal_rise,
                            removal_fall
                        ),
                    ],
                    "{port} in the {} view",
                    view.analysis
                );
            }
            assert!(cell.pin("din").unwrap().timing.iter().all(|group| matches!(
                group.timing_type,
                Some(TimingType::SetupRising | TimingType::HoldRising)
            )));
        }
        // The summary lists the arcs and the checks of the reset ports.
        for port in &ports {
            let input = model
                .summary
                .inputs
                .iter()
                .find(|input| input.name == *port)
                .unwrap();
            assert_eq!(input.combinational_outputs, ["dout"]);
            assert_eq!(
                input.checks,
                [TimingType::RecoveryRising, TimingType::RemovalRising]
            );
        }
        let dout = model
            .summary
            .outputs
            .iter()
            .find(|output| output.name == "dout")
            .unwrap();
        assert_eq!(dout.combinational_inputs, ports);
        assert_eq!(dout.launched_by, Some(sta::Transition::Rise));
        // A parent of two instances agrees with the flat netlist on the grid,
        // the clock and the resets at one slew: the exact domain, since the
        // transition of an edge that the clock and a reset both drive depends
        // on both slews, and each arc's table carries the other's
        // contribution at the slew they share.
        let mut errors = Errors::default();
        for &slew in &SEQ_SLEWS {
            for &load in &REG_LOADS {
                let driven = driven_clocked(&driven_case, &block, slew, slew, "dout", load);
                let seen = compare(&driven_case, &block, &model, &driven, false)?;
                errors.see([seen.arrival, seen.slew, seen.slack]);
                errors.checks += seen.checks.saturating_sub(1);
            }
        }
        eprintln!("{} on the grid: {}", case.top, errors.text());
        assert!(errors.checks > 0);
        assert!(errors.within(EXACT), "{}: {}", case.top, errors.text());
        // With the clock and the resets at unequal slews the arrivals and
        // the slacks stay exact and the transition of the driven edge errs
        // by the difference of the two arcs' transitions over the slews.
        let mut unequal = Errors::default();
        for &(clock, slew) in &[(10.0, 40.0), (40.0, 10.0)] {
            let driven = driven_clocked(&driven_case, &block, clock, slew, "dout", 20.0);
            let seen = compare(&driven_case, &block, &model, &driven, false)?;
            assert!(
                seen.arrival <= EXACT && seen.slack <= EXACT,
                "{} with the clock at {clock} ps and the resets at {slew} ps: {}",
                case.top,
                seen.text()
            );
            unequal.see([seen.arrival, seen.slew, seen.slack]);
        }
        eprintln!(
            "{} with the clock and the resets at unequal slews: {}",
            case.top,
            unequal.text()
        );
        assert!(
            unequal.within(UNEQUAL_RESET_SLEWS),
            "{} at unequal clock and reset slews: {}",
            case.top,
            unequal.text()
        );
    }
    Ok(())
}

/// The bound on the error under unequal clock and reset slews in the
/// designs of [`RESET_OUTS`], in ps: the transition of the edge the reset
/// drives, by which the clock-to-output arc and the reset arc differ at
/// most over the slew axis, 0.2 of the 0.2 that the slew of the pin adds.
const UNEQUAL_RESET_SLEWS: f64 = 0.1;

/// A set pin whose assertion reaches the data pin of a second flip-flop
/// through the preset arc: `sn` is released late and asserted early, as
/// `rn` is in `async_reset`, and the falling edge of `sn` is the latest and
/// the earliest arrival at `ff2/D`, on its rising edge.
const PRESET_DATA: Case = Case {
    top: "preset_data",
    slews: &SEQ_SLEWS,
    loads: &REG_LOADS,
    parent: "module parent_preset_data (clk, sn0, din0, dout0, sn1, din1, dout1);\n  input clk, sn0, din0, sn1, din1;\n  output dout0, dout1;\n  preset_data u0 (.clk(clk), .sn(sn0), .din(din0), .dout(dout0));\n  preset_data u1 (.clk(clk), .sn(sn1), .din(din1), .dout(dout1));\nendmodule\n",
    flat: "module flat_preset_data (clk, sn0, din0, dout0, sn1, din1, dout1);\n  input clk, sn0, din0, sn1, din1;\n  output dout0, dout1;\n  wire u0_clk1, u0_sn1, u0_q, u1_clk1, u1_sn1, u1_q;\n  BUF u0_ckbuf (.A(clk), .Z(u0_clk1));\n  BUF u0_snbuf (.A(sn0), .Z(u0_sn1));\n  DFFSN u0_ff1 (.CK(u0_clk1), .D(din0), .SN(u0_sn1), .Q(u0_q));\n  DFF u0_ff2 (.CK(u0_clk1), .D(u0_q), .Q(dout0));\n  BUF u1_ckbuf (.A(clk), .Z(u1_clk1));\n  BUF u1_snbuf (.A(sn1), .Z(u1_sn1));\n  DFFSN u1_ff1 (.CK(u1_clk1), .D(din1), .SN(u1_sn1), .Q(u1_q));\n  DFF u1_ff2 (.CK(u1_clk1), .D(u1_q), .Q(dout1));\nendmodule\n",
    shared: &["clk"],
};

#[test]
fn a_reset_reaching_a_data_pin_through_its_arc_is_checked_on_its_asserting_edge() -> R<()> {
    let library = library_with(&async_flop("DFFSN", &[(Kind::Preset, "SN", true)]))?;
    let verilog = "module preset_data (clk, sn, din, dout);\n  input clk, sn, din;\n  output dout;\n  wire clk1, sn1, q;\n  BUF ckbuf (.A(clk), .Z(clk1));\n  BUF snbuf (.A(sn), .Z(sn1));\n  DFFSN ff1 (.CK(clk1), .D(din), .SN(sn1), .Q(q));\n  DFF ff2 (.CK(clk1), .D(q), .Q(dout));\nendmodule\n";
    let sdc = "create_clock -name clk -period 100 -waveform {0 50} [get_ports clk]\n\
               set_propagated_clock [get_clocks clk]\n\
               set_input_transition 20 [get_ports {clk sn din}]\n\
               set_input_delay 50 -clock clk [get_ports din]\n\
               set_input_delay 90 -clock clk [get_ports sn]\n\
               set_input_delay -min 5 -clock clk [get_ports sn]\n\
               set_load 3 [get_nets clk1]\n\
               set_load 2 [get_nets sn1]\n\
               set_load 2 [get_nets q]\n\
               set_load -pin_load 10 [get_ports dout]\n\
               set_load 2 [get_nets dout]\n\
               set_output_delay 10 -clock clk [get_ports dout]\n\
               set_output_delay -min 20 -clock clk [get_ports dout]\n";
    let block = inline_block(&library, verilog, sdc)?;
    let model = extract_block(&block, axes(&SEQ_SLEWS, &REG_LOADS), Default::default())?;
    let case = &PRESET_DATA;
    // The falling edge of sn asserts the set and rises at ff2/D through the
    // preset arc: the setup and hold of ff2/D are the late and the early
    // check of that edge, in the recovery and the removal group, and the
    // recovery and the removal time of ff1/SN those of its rising and its
    // falling edge. At 20 ps at both ports: the clock buffer drives two
    // pins and 3 fF of wire in 23.6 ps with a 17 ps transition, the set
    // buffer 4 fF in 22.4 ps with 16 ps, and the preset arc 23.2 ps. So the
    // recovery time is 9 + 0.20 * 16 + 0.05 * 17 = 13.05 ps, 13.05 + 22.4 -
    // 23.6 = 11.85 ps at the port; the setup of ff2/D, behind the arc at
    // 45.6 ps with the 15.4 ps transition of the clock-to-output arc the
    // worse under max, is 8 + 0.25 * 15.4 = 11.85 ps, 11.85 + 45.6 - 23.6 =
    // 33.85 ps; and the removal time 4 + 0.10 * 16 + 0.05 * 17 = 6.45 ps,
    // 6.45 + 23.6 - 22.4 = 7.65 ps, the hold through the arc being the
    // looser check.
    for view in &model.views {
        let sn = view.library.cell("preset_data").unwrap().pin("sn").unwrap();
        assert_eq!(
            sn.timing
                .iter()
                .map(|group| (
                    group.timing_type,
                    group.rise_constraint.is_some(),
                    group.fall_constraint.is_some()
                ))
                .collect::<Vec<_>>(),
            [
                (Some(TimingType::RecoveryRising), true, true),
                (Some(TimingType::RemovalRising), false, true),
            ],
            "{} view",
            view.analysis
        );
    }
    near(
        constraint_at(
            &model,
            "sn",
            TimingType::RecoveryRising,
            "rise_constraint",
            20.0,
            20.0,
        ),
        11.85,
    );
    near(
        constraint_at(
            &model,
            "sn",
            TimingType::RecoveryRising,
            "fall_constraint",
            20.0,
            20.0,
        ),
        33.85,
    );
    near(
        constraint_at(
            &model,
            "sn",
            TimingType::RemovalRising,
            "fall_constraint",
            20.0,
            20.0,
        ),
        7.65,
    );
    // The output is launched by the clock alone, so the clock and the set
    // are swept independently, as in `async_reset`.
    let mut errors = Errors::default();
    for &clock in &SEQ_SLEWS {
        for &slew in &SEQ_SLEWS {
            for &load in &REG_LOADS {
                let driven = driven_clocked(case, &block, clock, slew, "dout", load);
                let seen = compare(case, &block, &model, &driven, false)?;
                errors.see([seen.arrival, seen.slew, seen.slack]);
                errors.checks += seen.checks.saturating_sub(1);
            }
        }
    }
    eprintln!("preset_data on the grid: {}", errors.text());
    assert!(errors.checks > 0);
    assert!(errors.within(EXACT), "preset_data: {}", errors.text());
    Ok(())
}

#[test]
fn reset_topologies_the_model_cannot_state_are_refused() -> R<()> {
    let library = library()?;
    let grid = axes(&SEQ_SLEWS, &REG_LOADS);
    let extract_with = |block: &Block<'_>| {
        extract(&MacroRequest {
            netlist: &block.netlist,
            library: block.library,
            constraints: &block.constraints,
            spef: None,
            axes: grid.clone(),
            reference_loads_ff: Default::default(),
        })
    };
    // A reset driven by a register.
    let registered = inline_block(
        &library,
        "module top (clk, din, dout);\n  input clk, din;\n  output dout;\n  wire q, clk1;\n  BUF ckbuf (.A(clk), .Z(clk1));\n  DFF ff0 (.CK(clk1), .D(din), .Q(q));\n  DFFRN ff1 (.CK(clk1), .D(q), .RN(q), .Q(dout));\nendmodule\n",
        &reset_sdc(&[]),
    )?;
    assert_eq!(
        extract_with(&registered),
        Err(ModelError::ResetSource {
            pin: "ff1/RN".to_owned()
        })
    );
    // A reset reached through the clear arc of another register.
    let tree = inline_block(
        &library,
        "module top (clk, rn, din, dout);\n  input clk, rn, din;\n  output dout;\n  wire q, rn1, clk1;\n  BUF ckbuf (.A(clk), .Z(clk1));\n  BUF rnbuf (.A(rn), .Z(rn1));\n  DFFRN ff1 (.CK(clk1), .D(din), .RN(rn1), .Q(q));\n  DFFRN ff2 (.CK(clk1), .D(din), .RN(q), .Q(dout));\nendmodule\n",
        &reset_sdc(&["rn"]),
    )?;
    assert_eq!(
        extract_with(&tree),
        Err(ModelError::ResetSource {
            pin: "ff2/RN".to_owned()
        })
    );
    // A reset pin an input reaches with both polarities.
    let both = inline_block(
        &library,
        "module top (clk, rn, din, dout);\n  input clk, rn, din;\n  output dout;\n  wire n1, n2, rn1, clk1;\n  BUF ckbuf (.A(clk), .Z(clk1));\n  NAND2 u1 (.A(rn), .B(din), .ZN(n1));\n  BUF u2 (.A(rn), .Z(n2));\n  NAND2 u3 (.A(n1), .B(n2), .ZN(rn1));\n  DFFRN ff1 (.CK(clk1), .D(din), .RN(rn1), .Q(dout));\nendmodule\n",
        &reset_sdc(&["rn"]),
    )?;
    assert_eq!(
        extract_with(&both),
        Err(ModelError::AmbiguousPolarity {
            input: "rn".to_owned(),
            pin: "ff1/RN".to_owned()
        })
    );
    // A clear arc on a cell without an ff group.
    let combinational = read(fixtures::cells())?.replacen(
        "timing_type : combinational;",
        "timing_type : clear;",
        1,
    );
    let library_c = Library::from_ast(&parse_library(&combinational)?)?;
    let chained = block(&fixtures::ALL[0], &library_c)?;
    assert_eq!(
        extract_with(&chained),
        Err(ModelError::UnhandledArc {
            pin: "u1/ZN".to_owned(),
            timing_type: Some(TimingType::Clear)
        })
    );
    // A recovery check against the other edge of the clock than the one the
    // registers capture on.
    let falling = library_with(
        &async_flop("DFFSN", &[(Kind::Preset, "SN", true)])
            .replace("recovery_rising", "recovery_falling"),
    )?;
    let other_edge = inline_block(
        &falling,
        &reset_design("top", "DFFSN", &[("sn", "SN")]),
        &reset_sdc(&["sn"]),
    )?;
    assert_eq!(
        extract_with(&other_edge),
        Err(ModelError::ResetCheckEdge {
            pin: "ff1/SN".to_owned(),
            timing_type: TimingType::RecoveryFalling
        })
    );
    Ok(())
}

#[test]
fn a_non_sequential_check_declared_first_is_refused() -> R<()> {
    let cells = read(fixtures::cells())?;
    for (conventional, non_sequential, timing_type) in [
        (
            "setup_rising",
            "non_seq_setup_rising",
            TimingType::NonSeqSetupRising,
        ),
        (
            "hold_rising",
            "non_seq_hold_rising",
            TimingType::NonSeqHoldRising,
        ),
    ] {
        // Copy the first such group, that of `DFF/D`, ahead of itself.
        let stated = format!("timing_type : {conventional};");
        let at = cells.find(&stated).ok_or("no check to copy")?;
        let start = cells[..at].rfind("timing () {").ok_or("no group")?;
        let end = start + cells[start..].find("\n      }\n").ok_or("no end")? + 9;
        let copy = cells[start..end].replace(&stated, &format!("timing_type : {non_sequential};"));
        let mixed = format!("{}{copy}      {}", &cells[..start], &cells[start..]);
        let library = Library::from_ast(&parse_library(&mixed)?)?;
        let block = block(&fixtures::ALL[2], &library)?;
        let result = extract(&MacroRequest {
            netlist: &block.netlist,
            library: block.library,
            constraints: &block.constraints,
            spef: block.spef.as_ref(),
            axes: axes(&SEQ_SLEWS, &REG_LOADS),
            reference_loads_ff: Default::default(),
        });
        assert_eq!(
            result,
            Err(ModelError::UnhandledArc {
                pin: "ff1/D".to_owned(),
                timing_type: Some(timing_type)
            })
        );
    }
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
            // A check between two registers on a propagated clock is given
            // the difference of the late and the early source latency back,
            // as `chronos::sta` gives it, so its required time moves by the
            // capture latency and by the credit: its slack does not move.
            let credited = propagation == ClockPropagation::Propagated && check.endpoint == "ff2/D";
            let credit = if credited { late - early } else { 0.0 };
            let required = capture
                + match check.analysis {
                    Analysis::Max => credit,
                    Analysis::Min => -credit,
                };
            assert!((check.required_ps - before.required_ps - required).abs() < 1e-9);
        }
    }
    Ok(())
}

#[test]
fn repeated_runs_are_byte_identical() -> R<()> {
    let library = library()?;
    for fixture in [
        &fixtures::ALL[1],
        &fixtures::ALL[2],
        &fixtures::ALL[3],
        &fixtures::RC_PIPELINE,
    ] {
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
    let block = block(fixture(case)?, &library)?;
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
        let input = &block.constraints.inputs[&block_port(case, port)];
        let InputReference::Clocked(delays) = &input.reference else {
            return Err("expected a clocked input".into());
        };
        let arrival = delays[0].values.rise.max.unwrap();
        text.push_str(&format!("set_input_transition {slew} [get_ports {port}]\nset_input_delay {arrival} -clock vclk [get_ports {port}]\n"));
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

/// The SDC text of the constraints of a parent: its clocks, with their
/// propagation, the transition and the delays of each input and the load
/// and the delays of each output.
fn parent_sdc(constraints: &TimingConstraints) -> String {
    let mut text = String::new();
    for (name, clock) in &constraints.clocks {
        let waveform: Vec<String> = clock
            .waveform
            .iter()
            .map(|edge| format!("{edge}"))
            .collect();
        text.push_str(&format!(
            "create_clock -name {name} -period {} -waveform {{{}}} [get_ports {}]\n",
            clock.period,
            waveform.join(" "),
            clock.sources.join(" ")
        ));
        if clock.propagation == ClockPropagation::Propagated {
            text.push_str(&format!("set_propagated_clock [get_clocks {name}]\n"));
        }
    }
    for (port, input) in &constraints.inputs {
        text.push_str(&format!(
            "set_input_transition {} [get_ports {port}]\n",
            input.transition_rise
        ));
        let clocked = constraints
            .clocks
            .values()
            .any(|clock| clock.sources.contains(port));
        if let (InputReference::Clocked(delays), false) = (&input.reference, clocked) {
            let delay = &delays[0];
            let clock = &delay.clock;
            text.push_str(&format!(
                "set_input_delay {} -clock {clock} [get_ports {port}]\nset_input_delay -min {} -clock {clock} [get_ports {port}]\n",
                delay.values.rise.max.unwrap(), delay.values.rise.min.unwrap()
            ));
        }
    }
    for (port, output) in &constraints.outputs {
        text.push_str(&format!(
            "set_load -pin_load {} [get_ports {port}]\nset_output_delay {} -clock {} [get_ports {port}]\nset_output_delay -min {} -clock {} [get_ports {port}]\n",
            output.pin_load,
            output.delays[0].values.rise.max.unwrap(),
            output.delays[0].clock,
            output.delays[0].values.rise.min.unwrap(),
            output.delays[0].clock
        ));
    }
    text
}

/// Has the oracle read each view of the model of a block with a reset and
/// time the parent with it, against `chronos::sta` on the same view, with
/// the clear and preset arcs enabled.
fn opensta_times_the_reset_views(
    sta: &chronos_harness::opensta::OpenSta,
    dir: &std::path::Path,
    case: &Case,
    block: &Block<'_>,
    model: &MacroModel,
) -> R<()> {
    let driven = driven_clocked(case, block, 20.0, 20.0, "dout", 10.0);
    let constraints = parent_constraints(case, block, &driven);
    let top = parent_top(case)?;
    let verilog = dir.join(top);
    std::fs::write(&verilog, case.parent)?;
    for view in &model.views {
        let path = dir.join(view.file_name());
        std::fs::write(&path, &view.liberty)?;
        let sdc = dir.join(format!("{top}_{}.sdc", view.analysis));
        std::fs::write(&sdc, parent_sdc(&constraints))?;
        let run = chronos_harness::opensta::StaRun::new(top)
            .liberty(&path)
            .verilog(&verilog)
            .sdc(&sdc)
            .preset_clear_arcs(true)
            .digits(6);
        let oracle = sta.report(&run)?;
        let source = parse_verilog(case.parent)?;
        let parent = link(&source.modules[0], &view.library)?;
        let result = time(&parent, &constraints, None)?;
        let report = chronos_harness::report::TimingReport::from_sta(top, &constraints, &result);
        let differences = chronos_harness::compare::compare(
            &report,
            &oracle.report,
            chronos_harness::compare::Tolerance { ps: 1e-3, ff: 1e-3 },
        );
        eprintln!(
            "OpenSTA beside chronos on the {} view of {}: {}",
            view.analysis, case.top, differences
        );
        assert!(differences.is_empty(), "{differences}");
    }
    Ok(())
}

#[test]
fn opensta_reads_the_views_of_a_block_with_a_reset() -> R<()> {
    let Some(sta) = chronos_harness::opensta::OpenSta::discover()? else {
        eprintln!("skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to time the model with the oracle");
        return Ok(());
    };
    let grid = axes(&SEQ_SLEWS, &REG_LOADS);
    let library = library()?;
    let dir = std::env::temp_dir().join(format!(
        "chronos-macro-opensta-reset-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir)?;
    // The reset fixture, and the designs whose reset reaches the output
    // through a clear or a preset arc, which the oracle searches only with
    // its `sta_preset_clear_arcs_enabled` set.
    let reset = block(&fixtures::ALL[3], &library)?;
    let model = extract_block(&reset, grid.clone(), Default::default())?;
    opensta_times_the_reset_views(&sta, &dir, &ASYNC_CASE, &reset, &model)?;
    let cells = format!(
        "{}{}{}",
        async_flop("DFFSN", &[(Kind::Preset, "SN", true)]),
        async_flop("DFFRP", &[(Kind::Clear, "RN", false)]),
        async_flop(
            "DFFRSN",
            &[(Kind::Clear, "RN", true), (Kind::Preset, "SN", true)]
        )
    );
    let library = library_with(&cells)?;
    for design in &RESET_OUTS {
        let ports: Vec<&str> = design.pins.iter().map(|(port, _)| *port).collect();
        let block = inline_block(
            &library,
            &reset_design(design.top, design.cell, design.pins),
            &reset_sdc(&ports),
        )?;
        let model = extract_block(&block, grid.clone(), Default::default())?;
        let case = reset_case(design.top, design.cell, design.pins);
        opensta_times_the_reset_views(&sta, &dir, &case, &block, &model)?;
    }
    std::fs::remove_dir_all(&dir)?;
    Ok(())
}

/// A `set_driving_cell` of the block's constraints drives no port of a
/// sample: every table is indexed by the swept slew at the port, so the
/// views are those of the block without the command. The reference analysis,
/// which finds the checks the model hides, keeps the cell: the path from
/// the driven port arrives at the register by the delay of the cell later.
#[test]
fn a_driving_cell_drives_no_port_of_a_sample() -> R<()> {
    let library = library()?;
    let fixture = fixtures::by_name("reg_to_reg").ok_or("reg_to_reg")?;
    let plain = block(fixture, &library)?;
    let mut driven = block(fixture, &library)?;
    let din = driven.constraints.inputs.get_mut("din").ok_or("din")?;
    din.transition_rise = 0.0;
    din.transition_fall = 0.0;
    din.driving_cell.set(
        None,
        None,
        sdc::DrivingCell {
            lib_cell: "BUF".to_owned(),
            pin: "Z".to_owned(),
            from_pin: "A".to_owned(),
            input_transition: sdc::RiseFall {
                rise: 0.0,
                fall: 0.0,
            },
        },
    );
    let grid = axes(&SEQ_SLEWS, &REG_LOADS);
    let plain = extract_block(&plain, grid.clone(), Default::default())?;
    let driven = extract_block(&driven, grid, Default::default())?;
    for (plain, driven) in plain.views.iter().zip(&driven.views) {
        assert_eq!(
            plain.liberty, driven.liberty,
            "the view states the block without the driving cell"
        );
    }
    let arrival = |model: &MacroModel, analysis| {
        model
            .summary
            .hidden_checks
            .iter()
            .find(|check| {
                check.startpoint == "din" && check.endpoint == "ff1/D" && check.analysis == analysis
            })
            .map(|check| check.arrival_ps)
            .ok_or("the check at ff1/D from din")
    };
    for analysis in [Analysis::Min, Analysis::Max] {
        // BUF at the 2.0 fF of ff1/D: 0.6 * 2.0 ps, on both edges.
        let moved = arrival(&driven, analysis)? - arrival(&plain, analysis)?;
        assert!(
            (moved - 1.2).abs() < 1e-9,
            "{analysis}: the path moved by {moved}"
        );
    }
    Ok(())
}
