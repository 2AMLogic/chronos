//! Times the routed SKY130 HD probe block, with its extracted SPEF, with
//! each of the six wire models of `chronos::sta` and with OpenSTA as a
//! child program, and compares the least slack of every endpoint.
//!
//! ```text
//! scripts/sky130-routed-probe.sh [--delay-calculator <name>]
//!     [--arc <from pin>,<to pin>,<rise or fall>]
//! ```
//!
//! The script places, routes and extracts the block and runs this probe on
//! the result (`chronos-harness/probes/sky130/ROUTED.md`). The output
//! directory gets:
//!
//! * `summary.md`: whether the comparison is complete, annotation coverage
//!   of both engines, and the statistics per model and check;
//! * `endpoints.csv`: the slack of every endpoint in every engine;
//! * `traces.md`: the path increments behind the five largest differences;
//! * `arc.md`: for the output edge of the cell arc `--arc` names, the net,
//!   the source and the loads behind each wire model's reading of its
//!   tables, and what OpenSTA's `report_dcalc` prints for the arc;
//! * `oracle.tcl`, `oracle_report.txt`, `oracle_stderr.txt`.
//!
//! The comparison is *incomplete* when the oracle is missing or fails, or
//! when either engine cannot read an input; the program then says so in
//! `summary.md` and exits with status 1. Endpoints one side lacks are
//! counted, not fatal.
//!
//! Endpoints are matched by the pair of pin (or output port) name and
//! analysis, after both engines report the least slack of that pair. The
//! check is taken from the pin: `D` is setup (`max`) or hold (`min`),
//! `RESET_B` and `SET_B` are recovery (`max`) or removal (`min`), and a
//! port is output delay, late (`max`) or early (`min`). The median is the
//! middle value, or the mean of the two middle ones; the 95th percentile is
//! the nearest-rank one, the value at rank `ceil(0.95 n)` of `n` sorted.

use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse as parse_verilog, Netlist, Terminal};
use chronos::sdc;
use chronos::spef;
use chronos::sta::{
    self, driver_loads, AnalysisOptions, DriverLoad, TableSegment, TimingConstraints, TimingResult,
    Transition, WireModel,
};
use chronos_harness::opensta::{diagnostic_records, parse_report, StaRun};
use chronos_harness::report::{Analysis, PathPoint, PathReport, TimingReport};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::time::Instant;

/// The delay calculator the oracle is told to use unless `--delay-calculator`
/// names another.
const CALCULATOR: &str = "dmp_ceff_elmore";

/// Precedes the delay calculation of the arc in the oracle's text.
const DCALC_LINE: &str = "CHRONOS_DCALC";

/// The checks, setup and hold first.
const CHECKS: [&str; 6] = [
    "setup",
    "hold",
    "recovery",
    "removal",
    "output late",
    "output early",
];

/// An endpoint and the analysis of its check.
type Key = (String, Analysis);

fn check(pin: &str, analysis: Analysis) -> &'static str {
    let late = analysis == Analysis::Max;
    match pin.rsplit_once('/').map(|(_, pin)| pin) {
        Some("D") if late => "setup",
        Some("D") => "hold",
        Some(_) if late => "recovery",
        Some(_) => "removal",
        None if late => "output late",
        None => "output early",
    }
}

struct Args {
    lib: PathBuf,
    netlist: PathBuf,
    sdc: PathBuf,
    spef: PathBuf,
    sta: Option<PathBuf>,
    calculator: String,
    top: String,
    out: PathBuf,
    arc: Option<Arc>,
}

/// A cell arc and the edge at its output.
struct Arc {
    from: String,
    to: String,
    edge: Transition,
}

impl Arc {
    fn parse(text: &str) -> Result<Self, String> {
        let parts: Vec<&str> = text.split(',').collect();
        let (&[from, to, edge], true) = (parts.as_slice(), !text.contains(char::is_whitespace))
        else {
            return Err(format!("--arc {text:?} is not <from>,<to>,<edge>"));
        };
        let edge = match edge {
            "rise" => Transition::Rise,
            "fall" => Transition::Fall,
            _ => return Err(format!("--arc: {edge:?} is neither rise nor fall")),
        };
        Ok(Self {
            from: from.to_owned(),
            to: to.to_owned(),
            edge,
        })
    }
}

fn arguments() -> Result<Args, String> {
    let mut values: HashMap<String, String> = HashMap::new();
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let value = args.next().ok_or(format!("{flag} needs a value"))?;
        values.insert(flag, value);
    }
    let mut take = |flag: &str| {
        values
            .remove(flag)
            .ok_or(format!("{flag} <value> is required"))
    };
    let parsed = Args {
        lib: take("--lib")?.into(),
        netlist: take("--netlist")?.into(),
        sdc: take("--sdc")?.into(),
        spef: take("--spef")?.into(),
        top: take("--top")?,
        out: take("--out")?.into(),
        sta: take("--sta").ok().map(PathBuf::from),
        arc: take("--arc").ok().map(|arc| Arc::parse(&arc)).transpose()?,
        calculator: take("--delay-calculator").unwrap_or_else(|_| CALCULATOR.to_owned()),
    };
    match values.keys().next() {
        Some(flag) => Err(format!("unknown argument {flag:?}")),
        None => Ok(parsed),
    }
}

/// The least slack of every endpoint of a report.
fn slacks(report: &TimingReport) -> BTreeMap<Key, f64> {
    let mut slacks = BTreeMap::new();
    for end in &report.endpoints {
        let slot = slacks
            .entry((end.pin.clone(), end.analysis))
            .or_insert(f64::INFINITY);
        *slot = f64::min(*slot, end.slack_ps);
    }
    slacks
}

/// The path with the least slack of an endpoint.
fn path<'a>(report: &'a TimingReport, key: &Key) -> Option<&'a PathReport> {
    report
        .paths
        .iter()
        .filter(|p| p.endpoint == key.0 && p.analysis == key.1)
        .min_by(|a, b| a.slack_ps.total_cmp(&b.slack_ps))
}

/// Median and nearest-rank 95th percentile and maximum of sorted values.
fn statistics(sorted: &[f64]) -> Option<(f64, f64, f64)> {
    let n = sorted.len();
    let max = *sorted.last()?;
    let median = (sorted[(n - 1) / 2] + sorted[n / 2]) / 2.0;
    let p95 = sorted[(n * 95).div_ceil(100) - 1];
    Some((median, p95, max))
}

/// The name a SPEF file gives the net bit spelled `name` in Verilog.
fn plain(name: &str) -> String {
    name.replace(['\\', ' '], "")
}

/// The net bit that the pin or port `report` names is tied to.
fn net_names(netlist: &Netlist<'_>) -> HashMap<String, String> {
    let mut names = HashMap::new();
    for bit in &netlist.nets {
        for &terminal in bit.driver.iter().chain(&bit.loads) {
            names.insert(netlist.report_name(terminal), plain(&bit.name));
        }
    }
    names
}

/// Which wires the SPEF file annotates, as `chronos` matches them.
fn chronos_coverage(netlist: &Netlist<'_>, spef: &spef::Spef) -> String {
    let blocks: HashSet<String> = spef.nets.iter().map(|net| plain(&net.name)).collect();
    let mut seen = HashSet::new();
    let (mut wires, mut annotated, mut used) = (0, 0, 0);
    let mut without = Vec::new();
    for (index, bit) in netlist.nets.iter().enumerate() {
        let aliases = netlist.aliases(chronos::netlist::NetId(index));
        if !seen.insert(aliases[0]) {
            continue;
        }
        let bits = || aliases.iter().map(|alias| &netlist.nets[alias.0]);
        if bit.driver.is_none() || bits().all(|bit| bit.loads.is_empty()) {
            continue;
        }
        wires += 1;
        let matched = bits().filter(|bit| blocks.contains(&plain(&bit.name)));
        let matched = matched.count();
        used += matched;
        if matched > 0 {
            annotated += 1;
        } else {
            without.push(plain(&bit.name));
        }
    }
    format!(
        "{annotated} of {wires} wires with a driver and a load annotated; \
         {} `*D_NET` blocks, {used} matched to those wires; unannotated: {}",
        spef.nets.len(),
        list(&without)
    )
}

fn list(names: &[String]) -> String {
    if names.is_empty() {
        "none".to_owned()
    } else {
        names
            .iter()
            .map(|n| format!("`{n}`"))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// One model's analysis.
struct Run {
    name: &'static str,
    result: TimingResult,
    report: TimingReport,
    elapsed_ms: f64,
}

struct Oracle {
    report: TimingReport,
    text: String,
    elapsed_ms: f64,
    diagnostics: Vec<String>,
}

fn run_oracle(args: &Args) -> Result<Oracle, String> {
    let sta = args.sta.as_ref().ok_or("no oracle: --sta was not given")?;
    let mut tcl = StaRun::new(&args.top)
        .liberty(&args.lib)
        .verilog(&args.netlist)
        .sdc(&args.sdc)
        .spef(&args.spef)
        .delay_calculator(&args.calculator)
        .preset_clear_arcs(true)
        .digits(6)
        .command_file();
    tcl.push_str("puts \"CHRONOS_VERSION\\t[sta::version]\"\n");
    tcl.push_str("report_parasitic_annotation -report_unannotated\n");
    if let Some(arc) = &args.arc {
        let _ = writeln!(
            tcl,
            "puts \"{DCALC_LINE}\"\n\
             report_dcalc -from [get_pins {{{}}}] -to [get_pins {{{}}}] -digits 6",
            arc.from, arc.to
        );
    }
    let file = args.out.join("oracle.tcl");
    std::fs::write(&file, tcl).map_err(|e| e.to_string())?;
    let started = Instant::now();
    let output = Command::new(sta)
        .args(["-no_init", "-no_splash", "-exit"])
        .arg(&file)
        .output()
        .map_err(|e| format!("cannot start {}: {e}", sta.display()))?;
    let elapsed_ms = started.elapsed().as_secs_f64() * 1e3;
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let errors = String::from_utf8_lossy(&output.stderr).into_owned();
    std::fs::write(args.out.join("oracle_report.txt"), &text).map_err(|e| e.to_string())?;
    std::fs::write(args.out.join("oracle_stderr.txt"), &errors).map_err(|e| e.to_string())?;
    let records: Vec<(&str, String)> = diagnostic_records(&text)
        .chain(diagnostic_records(&errors))
        .map(|(kind, _, line)| (kind, line.to_owned()))
        .collect();
    let error = records.iter().find(|(kind, _)| *kind == "error");
    if !output.status.success() || error.is_some() {
        let first = error.map_or_else(|| output.status.to_string(), |(_, line)| line.clone());
        return Err(format!("the oracle failed: {first}"));
    }
    let report = parse_report(&text).map_err(|e| format!("the oracle's report: {e}"))?;
    Ok(Oracle {
        report,
        text,
        elapsed_ms,
        diagnostics: records.into_iter().map(|(_, line)| line).collect(),
    })
}

/// The `report_parasitic_annotation` lines at the end of the oracle's text.
fn oracle_coverage(text: &str) -> String {
    let start = text
        .lines()
        .position(|line| line.contains("unannotated drivers"));
    match start {
        Some(start) => text
            .lines()
            .skip(start)
            .take_while(|line| *line != DCALC_LINE)
            .collect::<Vec<_>>()
            .join("\n")
            .trim_end()
            .to_owned(),
        None => "the oracle printed no annotation report".to_owned(),
    }
}

/// The delay the point at `pin` adds on the path.
fn increment<'a>(path: &'a PathReport, pin: &str) -> Option<&'a PathPoint> {
    path.points.iter().find(|point| point.pin == pin)
}

/// The largest wire delay of a routed signal net, by both engines.
fn common_wire(netlist: &Netlist<'_>, run: &Run, oracle: &TimingReport) -> Option<String> {
    let nets = net_names(netlist);
    let mut wires: Vec<_> = run.result.annotations.wires.iter().collect();
    let delay = |w: &&sta::WireDelay| w.rise.max.unwrap_or(0.0).max(w.fall.max.unwrap_or(0.0));
    wires.sort_by(|a, b| delay(b).total_cmp(&delay(a)));
    wires.into_iter().find_map(|wire| {
        let driver: Terminal = wire.driver;
        let load = netlist.report_name(wire.load);
        let driver = netlist.report_name(driver);
        if !load.contains('/') || !driver.contains('/') {
            return None;
        }
        let point = oracle
            .paths
            .iter()
            .filter(|p| p.analysis == Analysis::Max)
            .flat_map(|p| &p.points)
            .find(|point| point.pin == load && point.delay_ps > 0.0)?;
        Some(format!(
            "net `{}`, `{driver}` to `{load}`: `chronos` ({}) {:.6} ps rise, {:.6} ps fall (max); \
             OpenSTA {:.6} ps on the {:?} edge of its worst path through the load",
            nets.get(&load)?,
            run.name,
            wire.rise.max?,
            wire.fall.max?,
            point.delay_ps,
            point.transition,
        ))
    })
}

/// One compared endpoint of one model.
struct Difference<'a> {
    run: &'a Run,
    key: Key,
    chronos: f64,
    oracle: f64,
}

/// Both paths behind a difference, pin by pin.
fn trace(netlist: &Netlist<'_>, oracle: &TimingReport, d: &Difference<'_>) -> String {
    let nets = net_names(netlist);
    let mut text = format!(
        "## {}, {}, `{}`\n\n`chronos` slack {:.6} ps, OpenSTA slack {:.6} ps, \
         difference {:.6} ps.\n\n",
        d.run.name,
        check(&d.key.0, d.key.1),
        d.key.0,
        d.chronos,
        d.oracle,
        d.chronos - d.oracle
    );
    let (Some(ours), Some(theirs)) = (path(&d.run.report, &d.key), path(oracle, &d.key)) else {
        text.push_str("A path is missing.\n\n");
        return text;
    };
    let _ = writeln!(
        text,
        "Required time: `chronos` {:.6} ps, OpenSTA {:.6} ps. Arrival: `chronos` {:.6} ps, \
         OpenSTA {:.6} ps. An input pin's increment is a wire delay, an output pin's a cell arc.\n",
        ours.required_ps, theirs.required_ps, ours.arrival_ps, theirs.arrival_ps
    );
    text.push_str("| Pin | Net | `chronos` incr ps | OpenSTA incr ps | `chronos` slew ps | OpenSTA slew ps |\n|---|---|---|---|---|---|\n");
    let mut pins: Vec<&str> = theirs.points.iter().map(|p| p.pin.as_str()).collect();
    let known: BTreeSet<&str> = pins.iter().copied().collect();
    pins.extend(
        ours.points
            .iter()
            .map(|p| p.pin.as_str())
            .filter(|pin| !known.contains(pin)),
    );
    let number = |value: Option<f64>| value.map_or("—".to_owned(), |v| format!("{v:.3}"));
    for pin in pins {
        let a = increment(ours, pin);
        let b = increment(theirs, pin);
        let _ = writeln!(
            text,
            "| `{pin}` | `{}` | {} | {} | {} | {} |",
            nets.get(pin).map_or("—", String::as_str),
            number(a.map(|p| p.delay_ps)),
            number(b.map(|p| p.delay_ps)),
            number(a.and_then(|p| p.slew_ps)),
            number(b.and_then(|p| p.slew_ps)),
        );
    }
    text.push('\n');
    text
}

/// Each wire model's reading of the arc, and the oracle's.
fn arc_loads(
    arc: &Arc,
    netlist: &Netlist<'_>,
    constraints: &TimingConstraints,
    spef: &spef::Spef,
    runs: &[Run],
    oracle: Option<&Oracle>,
) -> Result<String, String> {
    let mut text = format!(
        "# `{}` to `{}`, output {:?}\n\n\
         | Model | Input slew ps | Load used | `Rd` kΩ | `t0` ps | `Tr` ps | `Cd` fF | `Cs` fF | \
         Delay table segment fF | Transition table segment fF | Delay ps | Slew ps |\n\
         |---|---|---|---|---|---|---|---|---|---|---|---|\n",
        arc.from, arc.to, arc.edge
    );
    let segment = |segment: Option<TableSegment>| {
        segment.map_or("—".to_owned(), |s| {
            format!("{:.4} to {:.4}", s.low, s.high)
        })
    };
    let mut nets = BTreeSet::new();
    let mut found = false;
    for (run, wire_model) in runs.iter().filter_map(|run| {
        let model = WireModel::ALL.into_iter().find(|m| m.name() == run.name)?;
        Some((run, model))
    }) {
        let input = run
            .result
            .slews
            .iter()
            .find(|slew| slew.pin == arc.from)
            .ok_or(format!("no slew at {}", arc.from))?
            .slew;
        let options = AnalysisOptions {
            slew_thresholds: netlist.library.slew_thresholds,
            wire_model,
            ..AnalysisOptions::default()
        };
        let timings = driver_loads(
            netlist,
            constraints,
            Some(spef),
            &options,
            &arc.from,
            &arc.to,
            arc.edge,
            input,
        )
        .map_err(|e| format!("the loads of {} under {}: {e}", arc.to, run.name))?;
        for timing in timings {
            found = true;
            let (used, source, loads) = match timing.load {
                DriverLoad::Effective(load) => (
                    "converged".to_owned(),
                    format!(
                        "{:.6} | {:.3} | {:.3}",
                        load.rd_kohm, load.start_ps, load.ramp_ps
                    ),
                    (load.delay_ff, load.slew_ff),
                ),
                DriverLoad::Total => (
                    "total".to_owned(),
                    "— | — | —".to_owned(),
                    (timing.total_ff, timing.total_ff),
                ),
                DriverLoad::Fallback(reason) => (
                    format!("total, fallback: {reason:?}"),
                    "— | — | —".to_owned(),
                    (timing.total_ff, timing.total_ff),
                ),
            };
            let _ = writeln!(
                text,
                "| `{}` | {input:.3} | {used} | {source} | {:.4} | {:.4} | {} | {} | {:.3} | {:.3} |",
                run.name,
                loads.0,
                loads.1,
                segment(timing.delay_segment),
                segment(timing.slew_segment),
                timing.delay,
                timing.slew
            );
            if let Some(pi) = timing.pi {
                nets.insert(format!(
                    "Net: {:.4} fF in total; pi model `C1` {:.4} fF, `R` {:.3} Ω, `C2` {:.4} fF.",
                    timing.total_ff, pi.near_ff, pi.ohms, pi.far_ff
                ));
            }
        }
    }
    if !found {
        return Err(format!("no timed arc {} to {}", arc.from, arc.to));
    }
    for net in nets {
        let _ = write!(text, "\n{net}\n");
    }
    if let Some((_, dcalc)) = oracle.and_then(|oracle| oracle.text.split_once(DCALC_LINE)) {
        let _ = write!(
            text,
            "\nOpenSTA `report_dcalc`:\n\n```text\n{}\n```\n",
            dcalc.trim()
        );
    }
    Ok(text)
}

fn compare(args: &Args) -> Result<String, String> {
    let read =
        |path: &Path| std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()));
    let liberty = read(&args.lib)?;
    let ast = parse_library(&liberty).map_err(|e| format!("liberty: {e}"))?;
    let library = Library::from_ast(&ast).map_err(|e| format!("liberty: {e}"))?;
    let verilog = read(&args.netlist)?;
    let design = parse_verilog(&verilog).map_err(|e| format!("netlist: {e}"))?;
    let module = design.module(&args.top).ok_or("no top module")?;
    let netlist = link(module, &library).map_err(|e| format!("link: {e}"))?;
    let constraints =
        sdc::parse(&read(&args.sdc)?, &netlist, &library).map_err(|e| format!("sdc: {e}"))?;
    let constraints = TimingConstraints::try_from(&constraints).map_err(|e| format!("sdc: {e}"))?;
    let started = Instant::now();
    let parasitics =
        spef::parse(&read(&args.spef)?).map_err(|e| format!("{}: {e}", args.spef.display()))?;
    let spef_ms = started.elapsed().as_secs_f64() * 1e3;

    let mut runs = Vec::new();
    let mut failures = Vec::new();
    for wire_model in WireModel::ALL {
        let name = wire_model.name();
        let options = AnalysisOptions {
            slew_thresholds: library.slew_thresholds,
            wire_model,
            ..AnalysisOptions::default()
        };
        let started = Instant::now();
        match sta::analyze_with_options(&netlist, &constraints, Some(&parasitics), &options) {
            Ok(result) => runs.push(Run {
                name,
                elapsed_ms: started.elapsed().as_secs_f64() * 1e3,
                report: TimingReport::from_sta(&netlist.module, &constraints, &result),
                result,
            }),
            Err(error) => failures.push(format!("`chronos` under {name}: {error}")),
        }
    }
    let oracle = match run_oracle(args) {
        Ok(oracle) => Some(oracle),
        Err(error) => {
            failures.push(error);
            None
        }
    };
    if let Some(arc) = &args.arc {
        let text = arc_loads(
            arc,
            &netlist,
            &constraints,
            &parasitics,
            &runs,
            oracle.as_ref(),
        );
        match text {
            Ok(text) => {
                std::fs::write(args.out.join("arc.md"), text).map_err(|e| e.to_string())?;
            }
            Err(error) => failures.push(error),
        }
    }

    // Evidence that both engines annotated a wire. Without it the comparison
    // is incomplete, and its statistics are still stated.
    let evidence = oracle.as_ref().and_then(|oracle| {
        let found = runs
            .first()
            .and_then(|run| common_wire(&netlist, run, &oracle.report));
        if found.is_none() {
            failures.push("no routed signal net with a nonzero wire delay in both engines".into());
        }
        found
    });

    let mut text = String::new();
    if failures.is_empty() {
        text.push_str("**Comparison: complete.**\n\n");
    } else {
        let _ = writeln!(
            text,
            "**Comparison: INCOMPLETE.** {}\n",
            failures.join("; ")
        );
    }
    let _ = writeln!(
        text,
        "OpenSTA delay calculator: `{}`. Clock: as the SDC states it, \
         ideal (no `set_propagated_clock`).\n",
        args.calculator
    );
    let _ = writeln!(
        text,
        "`chronos` annotation: {}.\n",
        chronos_coverage(&netlist, &parasitics)
    );
    let _ = writeln!(
        text,
        "`chronos` sections of the SPEF skipped: {}.\n",
        parasitics.skipped.len()
    );
    let _ = writeln!(text, "Elapsed: SPEF parse {spef_ms:.0} ms.");
    for run in &runs {
        let _ = writeln!(
            text,
            "- `chronos` {}: analysis {:.0} ms",
            run.name, run.elapsed_ms
        );
    }
    let Some(oracle) = oracle else {
        return Ok(text);
    };
    let _ = writeln!(
        text,
        "- OpenSTA, whole process: {:.0} ms\n\nOpenSTA annotation:\n\n```text\n{}\n```\n",
        oracle.elapsed_ms,
        oracle_coverage(&oracle.text)
    );
    let _ = writeln!(
        text,
        "OpenSTA warnings and errors: {}.\n",
        list(&oracle.diagnostics)
    );
    if let Some(evidence) = evidence {
        let _ = writeln!(text, "Wire delay on a common net: {evidence}.\n");
    }

    let reference = slacks(&oracle.report);
    let ours: Vec<BTreeMap<Key, f64>> = runs.iter().map(|run| slacks(&run.report)).collect();
    let mut differences = Vec::new();
    text.push_str("| Model | Check | Matched | Only `chronos` | Only OpenSTA | Median ps | p95 ps | Max ps |\n|---|---|---|---|---|---|---|---|\n");
    let mut only = BTreeSet::new();
    for (run, slack) in runs.iter().zip(&ours) {
        for class in CHECKS {
            let of_class = |key: &&Key| check(&key.0, key.1) == class;
            let mut absolute = Vec::new();
            for (key, &value) in slack.iter().filter(|(key, _)| of_class(key)) {
                if let Some(&oracle) = reference.get(key) {
                    absolute.push((value - oracle).abs());
                    differences.push(Difference {
                        run,
                        key: key.clone(),
                        chronos: value,
                        oracle,
                    });
                }
            }
            let left: Vec<_> = slack
                .keys()
                .filter(of_class)
                .filter(|key| !reference.contains_key(*key))
                .collect();
            let right: Vec<_> = reference
                .keys()
                .filter(of_class)
                .filter(|key| !slack.contains_key(*key))
                .collect();
            for key in left.iter().chain(&right) {
                only.insert(format!("{} ({class})", key.0));
            }
            absolute.sort_by(f64::total_cmp);
            let numbers = statistics(&absolute)
                .map_or("— | — | —".to_owned(), |(m, p, x)| {
                    format!("{m:.4} | {p:.4} | {x:.4}")
                });
            let _ = writeln!(
                text,
                "| {} | {class} | {} | {} | {} | {numbers} |",
                run.name,
                absolute.len(),
                left.len(),
                right.len()
            );
        }
    }
    let only: Vec<String> = only.into_iter().collect();
    let _ = writeln!(text, "\nUnmatched endpoints: {}.", list(&only));

    // Every endpoint any engine reports, one row each.
    let keys: BTreeSet<&Key> = ours
        .iter()
        .chain([&reference])
        .flat_map(|m| m.keys())
        .collect();
    let mut csv = "analysis,check,endpoint,opensta_slack_ps".to_owned();
    for run in &runs {
        let _ = write!(csv, ",{}_slack_ps", run.name);
    }
    csv.push('\n');
    for key in keys {
        let _ = write!(csv, "{},{},{}", key.1, check(&key.0, key.1), key.0);
        for slack in std::iter::once(&reference).chain(&ours) {
            match slack.get(key) {
                Some(value) => {
                    let _ = write!(csv, ",{value:.6}");
                }
                None => csv.push(','),
            }
        }
        csv.push('\n');
    }
    std::fs::write(args.out.join("endpoints.csv"), csv).map_err(|e| e.to_string())?;

    differences.sort_by(|a, b| {
        (b.chronos - b.oracle)
            .abs()
            .total_cmp(&(a.chronos - a.oracle).abs())
    });
    let traces: String = differences
        .iter()
        .take(5)
        .map(|d| trace(&netlist, &oracle.report, d))
        .collect();
    std::fs::write(
        args.out.join("traces.md"),
        format!("# The five largest differences\n\n{}\n", traces.trim_end()),
    )
    .map_err(|e| e.to_string())?;
    Ok(text)
}

/// Runs the comparison and writes `summary.md`; true when it is complete.
fn run(args: &Args) -> Result<bool, String> {
    std::fs::create_dir_all(&args.out).map_err(|e| format!("{}: {e}", args.out.display()))?;
    for stale in [
        "summary.md",
        "endpoints.csv",
        "traces.md",
        "arc.md",
        "oracle_report.txt",
    ] {
        let _ = std::fs::remove_file(args.out.join(stale));
    }
    let text =
        compare(args).unwrap_or_else(|error| format!("**Comparison: INCOMPLETE.** {error}\n"));
    println!("{text}");
    std::fs::write(args.out.join("summary.md"), &text).map_err(|e| format!("summary.md: {e}"))?;
    Ok(text.starts_with("**Comparison: complete.**"))
}

fn main() -> ExitCode {
    let args = match arguments() {
        Ok(args) => args,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chronos_harness::fixtures;

    #[test]
    fn the_percentile_is_the_nearest_rank_one() {
        let values: Vec<f64> = (1..=41).map(f64::from).collect();
        assert_eq!(statistics(&values), Some((21.0, 39.0, 41.0)));
        assert_eq!(statistics(&[1.0, 2.0]), Some((1.5, 2.0, 2.0)));
        assert_eq!(statistics(&[]), None);
    }

    #[test]
    fn the_check_of_an_endpoint_follows_its_pin() {
        assert_eq!(check("u/D", Analysis::Max), "setup");
        assert_eq!(check("u/D", Analysis::Min), "hold");
        assert_eq!(check("u/RESET_B", Analysis::Max), "recovery");
        assert_eq!(check("u/SET_B", Analysis::Min), "removal");
        assert_eq!(check("q[0]", Analysis::Max), "output late");
        assert_eq!(check("q[0]", Analysis::Min), "output early");
    }

    #[test]
    fn an_arc_is_two_pins_and_an_edge() {
        let arc = Arc::parse("_1_/A,_1_/Y,fall").unwrap();
        assert_eq!((arc.from.as_str(), arc.to.as_str()), ("_1_/A", "_1_/Y"));
        assert_eq!(arc.edge, Transition::Fall);
        for text in ["_1_/A,_1_/Y", "_1_/A,_1_/Y,down", "a b,c,rise", ""] {
            assert!(Arc::parse(text).is_err(), "{text:?}");
        }
    }

    /// A run on the `inv_chain` fixture with a SPEF file of the given text
    /// and no oracle.
    fn incomplete(name: &str, spef: &str) -> String {
        let fixture = &fixtures::ALL[0];
        let out = std::env::temp_dir().join(format!("sky130-routed-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("in.spef"), spef).unwrap();
        let args = Args {
            lib: fixtures::cells(),
            netlist: fixture.verilog(),
            sdc: fixture.sdc(),
            spef: out.join("in.spef"),
            sta: None,
            arc: None,
            calculator: CALCULATOR.to_owned(),
            top: fixture.name.to_owned(),
            out: out.clone(),
        };
        assert_eq!(run(&args), Ok(false));
        assert!(!out.join("endpoints.csv").exists());
        let text = std::fs::read_to_string(out.join("summary.md")).unwrap();
        std::fs::remove_dir_all(out).unwrap();
        assert!(text.starts_with("**Comparison: INCOMPLETE.**"), "{text}");
        text
    }

    #[test]
    fn a_spef_file_that_cannot_be_read_is_an_incomplete_comparison() {
        let text = incomplete("spef", "not SPEF\n");
        assert!(text.contains("in.spef"), "{text}");
    }

    #[test]
    fn a_missing_oracle_is_an_incomplete_comparison() {
        let header = "*SPEF \"IEEE 1481-1999\"\n*DESIGN \"d\"\n*DATE \"d\"\n*VENDOR \"v\"\n\
                      *PROGRAM \"p\"\n*VERSION \"1\"\n*DESIGN_FLOW \"f\"\n*DIVIDER /\n\
                      *DELIMITER :\n*BUS_DELIMITER []\n*T_UNIT 1 NS\n*C_UNIT 1 PF\n\
                      *R_UNIT 1 OHM\n*L_UNIT 1 HENRY\n";
        let text = incomplete("oracle", header);
        assert!(text.contains("no oracle"), "{text}");
    }
}
