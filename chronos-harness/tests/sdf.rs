//! SDF from an analysis: the golden file of each fixture, what it states
//! against the hand-derived report, the oracle's own SDF on the fixtures
//! without parasitics, and the round trip through the oracle's reader (the
//! live tests skip when `sta` is absent).

use std::path::{Path, PathBuf};

use chronos::graph::build;
use chronos::liberty::{parse as parse_library, Library};
use chronos::netlist::{link, parse, Netlist};
use chronos::sdf;
use chronos::sta::{self, TimingConstraints, TimingResult};
use chronos_harness::compare::{compare, Tolerance};
use chronos_harness::fixtures::{self, Fixture};
use chronos_harness::opensta::{OpenSta, StaRun};
use chronos_harness::report::{Analysis, PathPoint, TimingReport, Transition};

/// The largest accepted difference between two delays of the oracle's SDF
/// file and ours, in ps. Both print six decimals; the oracle computes in
/// single precision, which shows in the sixth one.
const PRINTED: f64 = 1e-4;

fn stdcells() -> Library {
    Library::from_ast(&parse_library(&std::fs::read_to_string(fixtures::cells()).unwrap()).unwrap())
        .unwrap()
}

/// The analysis of `fixture`: its netlist and its timing.
fn analyzed(fixture: &Fixture) -> (Netlist<'static>, TimingResult) {
    let library = Box::leak(Box::new(stdcells()));
    let source = std::fs::read_to_string(fixture.verilog()).unwrap();
    let design = parse(&source).unwrap();
    let netlist = link(design.module(fixture.top()).unwrap(), library).unwrap();
    let graph = build(&netlist).unwrap();
    let source = std::fs::read_to_string(fixture.sdc()).unwrap();
    let constraints =
        TimingConstraints::try_from(&chronos::sdc::parse(&source, &netlist, library).unwrap())
            .unwrap();
    let timing = match fixture.spef() {
        Some(path) => {
            let parasitics = chronos::spef::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
            sta::analyze_with_spef(&netlist, &graph, &constraints, &parasitics).unwrap()
        }
        None => sta::analyze(&netlist, &graph, &constraints).unwrap(),
    };
    (netlist, timing)
}

fn golden(fixture: &Fixture) -> TimingReport {
    let text = std::fs::read_to_string(fixture.golden()).unwrap();
    let report = TimingReport::from_json(&text).unwrap();
    report.validate().unwrap();
    report
}

fn fixture_run(fixture: &Fixture) -> StaRun {
    let run = StaRun::new(fixture.top())
        .liberty(fixtures::cells())
        .verilog(fixture.verilog())
        .sdc(fixture.sdc());
    match fixture.spef() {
        Some(spef) => run.spef(spef),
        None => run,
    }
}

fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/opensta")
}

fn captured(name: &str) -> String {
    std::fs::read_to_string(data_dir().join(format!("{name}.sdf")))
        .unwrap_or_else(|e| panic!("read {name}.sdf: {e}"))
}

/// A directory under `target` that goes away with the test that filled it.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir =
            Path::new("target").join(format!("chronos-harness-sdf-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn each_fixture_is_written_as_its_golden_sdf() {
    for fixture in fixtures::ALL {
        let (netlist, timing) = analyzed(fixture);
        let file = sdf::write(&netlist, &timing.annotations).unwrap();
        assert_eq!(
            file,
            std::fs::read_to_string(fixture.golden_sdf()).unwrap(),
            "{}",
            fixture.name
        );
    }
}

#[test]
fn the_golden_sdf_states_the_delays_and_the_checks_of_the_golden_report() {
    for fixture in fixtures::ALL {
        let file = Sdf::parse(&std::fs::read_to_string(fixture.golden_sdf()).unwrap());
        let golden = golden(fixture);
        assert_eq!(file.design, fixture.top(), "{}", fixture.name);
        for path in &golden.paths {
            // The capture clock network is read under the other analysis.
            let sides = [
                (&path.points, path.analysis),
                (&path.capture_points, other(path.analysis)),
            ];
            for (points, analysis) in sides {
                for pair in points.windows(2) {
                    if let Some(delay) = arc_delay(&file, &pair[0], &pair[1], analysis) {
                        assert!(
                            (delay - pair[1].delay_ps).abs() < PRINTED,
                            "{}: {} states {delay}, the report {}",
                            fixture.name,
                            pair[1].pin,
                            pair[1].delay_ps
                        );
                    }
                }
            }
            for adjustment in &path.adjustments {
                let endpoint = path.points.last().unwrap();
                let (kind, end, reported) = match adjustment.label.as_str() {
                    "library setup time" => ("SETUP", 1, -adjustment.delay_ps),
                    "library hold time" => ("HOLD", 0, adjustment.delay_ps),
                    "library recovery time" => ("RECOVERY", 1, -adjustment.delay_ps),
                    "library removal time" => ("REMOVAL", 0, adjustment.delay_ps),
                    _ => continue,
                };
                let data = match endpoint.transition {
                    Transition::Rise => "posedge",
                    Transition::Fall => "negedge",
                };
                let entry = file
                    .entries
                    .iter()
                    .find(|entry| {
                        entry.kind == kind
                            && entry.instance == endpoint.pin.rsplit_once('/').map_or("", |p| p.0)
                            && entry.edges == [data, "posedge"]
                    })
                    .unwrap_or_else(|| {
                        panic!("{}: no {kind} on {data} at {}", fixture.name, endpoint.pin)
                    });
                let value = entry.values[0][end].unwrap();
                assert!(
                    (value - reported).abs() < PRINTED,
                    "{}: {kind} states {value}, the report {reported}",
                    fixture.name
                );
            }
        }
    }
}

fn other(analysis: Analysis) -> Analysis {
    match analysis {
        Analysis::Min => Analysis::Max,
        Analysis::Max => Analysis::Min,
    }
}

/// The delay the `IOPATH` from `from` to `to` states for the edge at `to`
/// under `analysis`, when both are pins of one instance; `None` for a wire.
fn arc_delay(file: &Sdf, from: &PathPoint, to: &PathPoint, analysis: Analysis) -> Option<f64> {
    let (instance, from_pin) = from.pin.rsplit_once('/')?;
    let (other, to_pin) = to.pin.rsplit_once('/')?;
    if instance != other {
        return None;
    }
    let entry = file
        .entries
        .iter()
        .find(|entry| {
            entry.kind == "IOPATH"
                && entry.instance == instance
                && entry.ports == [from_pin, to_pin]
        })
        .unwrap_or_else(|| panic!("no IOPATH from {from_pin} to {to_pin} in {instance}"));
    let edge = match to.transition {
        Transition::Rise => 0,
        Transition::Fall => 1,
    };
    let end = match analysis {
        Analysis::Min => 0,
        Analysis::Max => 1,
    };
    Some(entry.values[edge][end].unwrap())
}

#[test]
fn the_oracle_sdf_agrees_with_ours_value_for_value() {
    for fixture in fixtures::lumped() {
        let (netlist, timing) = analyzed(fixture);
        let ours = Sdf::parse(&sdf::write(&netlist, &timing.annotations).unwrap());
        let oracle = Sdf::parse(&captured(fixture.name));
        assert_eq!(ours.design, oracle.design);

        // The structural differences, each for its reason:
        //
        // * The oracle states a date, a vendor, a program, a version, a
        //   voltage, a process and a temperature. None is computed by the
        //   analysis, and a date would change the bytes from run to run.
        assert_eq!(
            oracle.header,
            [
                "SDFVERSION",
                "DESIGN",
                "DATE",
                "VENDOR",
                "PROGRAM",
                "VERSION",
                "DIVIDER",
                "VOLTAGE",
                "PROCESS",
                "TEMPERATURE",
                "TIMESCALE",
            ]
        );
        assert_eq!(
            ours.header,
            ["SDFVERSION", "DESIGN", "DIVIDER", "TIMESCALE"]
        );
        assert_eq!(oracle.timescale, ours.timescale);
        // * The oracle writes an `INTERCONNECT` of zero for every net,
        //   although no net has parasitics. We write one only where a net
        //   has an extracted wire delay, so here there is none.
        let wires: Vec<&Entry> = oracle
            .entries
            .iter()
            .filter(|entry| entry.kind == "INTERCONNECT")
            .collect();
        assert!(!wires.is_empty(), "{}", fixture.name);
        assert!(wires
            .iter()
            .all(|entry| entry.values == [[Some(0.0), Some(0.0)]]));
        assert!(!ours
            .entries
            .iter()
            .any(|entry| entry.kind == "INTERCONNECT"));
        assert!(!ours.entries.iter().any(|entry| entry.instance.is_empty()));

        // * The oracle sorts its cells by instance name and its checks, with
        //   `REMOVAL` before `RECOVERY` and `HOLD` before `SETUP`, and
        //   `negedge` before `posedge`; we keep the order of the netlist and
        //   of the cell. The comparison is by name.
        // * The oracle writes one value for an arc whose two delays are
        //   equal, which then states both; we always write a rising and a
        //   falling one.
        let mut compared = 0;
        for entry in oracle
            .entries
            .iter()
            .filter(|entry| entry.kind != "INTERCONNECT")
        {
            let ours = ours
                .entries
                .iter()
                .find(|ours| {
                    ours.kind == entry.kind
                        && ours.instance == entry.instance
                        && ours.ports == entry.ports
                        && (ours.kind == "IOPATH" || ours.edges == entry.edges)
                })
                .unwrap_or_else(|| {
                    panic!(
                        "{}: the oracle states {entry:?}, which we do not",
                        fixture.name
                    )
                });
            // A delay states a rising and a falling output edge, unless the
            // oracle wrote one value for the two; a check states one.
            let outputs = ours.values.len();
            assert_eq!(
                outputs,
                if entry.kind == "IOPATH" { 2 } else { 1 },
                "{entry:?}"
            );
            let stated = entry.values.len();
            assert!(stated == outputs || (entry.kind == "IOPATH" && stated == 1));
            for (edge, value) in ours.values.iter().enumerate() {
                for end in 0..2 {
                    let (a, b) = (entry.values[edge.min(stated - 1)][end], value[end]);
                    assert_eq!(a.is_some(), b.is_some(), "{entry:?} vs {ours:?}");
                    if let (Some(a), Some(b)) = (a, b) {
                        assert!(
                            (a - b).abs() < PRINTED,
                            "{}: the oracle states {a}, we state {b}: {entry:?}",
                            fixture.name
                        );
                        compared += 1;
                    }
                }
            }
        }
        // And we state nothing the oracle does not.
        assert_eq!(
            ours.entries
                .iter()
                .filter(|entry| entry.kind != "INTERCONNECT")
                .count(),
            oracle
                .entries
                .iter()
                .filter(|entry| entry.kind != "INTERCONNECT")
                .count(),
            "{}",
            fixture.name
        );
        eprintln!("{}: {compared} values compared", fixture.name);
    }
}

#[test]
fn the_command_file_reads_and_writes_sdf() {
    let plain = StaRun::new("reg_to_reg").sdc("reg_to_reg.sdc");
    let tcl = plain.command_file();
    assert!(!tcl.contains("read_sdf"));
    assert!(tcl.contains("report_checks"));

    let tcl = plain.clone().sdf("out.sdf").command_file();
    let lines: Vec<&str> = tcl.lines().collect();
    let at = |line: &str| lines.iter().position(|l| *l == line).unwrap();
    assert_eq!(
        at(r#"read_sdc "reg_to_reg.sdc""#) + 1,
        at(r#"read_sdf "out.sdf""#)
    );
    assert!(
        at(r#"read_sdf "out.sdf""#)
            < lines
                .iter()
                .position(|l| l.starts_with("report_checks "))
                .unwrap()
    );

    let tcl = plain.write_sdf("opensta [1].sdf").digits(6).command_file();
    assert!(!tcl.contains("report_checks"));
    assert!(!tcl.contains("read_sdf"));
    assert_eq!(
        tcl.trim_end().lines().last(),
        Some(r#"write_sdf -digits 6 "opensta \[1].sdf""#)
    );
}

#[test]
fn the_live_oracle_writes_the_captured_sdf() {
    let Some(sta) = OpenSta::discover().unwrap() else {
        eprintln!("skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle");
        return;
    };
    eprintln!("running oracle {}", sta.path().display());
    let scratch = Scratch::new("capture");
    for fixture in fixtures::lumped() {
        let path = scratch.file(&format!("{}.sdf", fixture.name));
        let status = sta
            .run_raw(&fixture_run(fixture).write_sdf(&path).digits(6))
            .unwrap_or_else(|e| panic!("{}: {e}", fixture.name));
        assert!(status.success(), "{}", fixture.name);
        let live = std::fs::read_to_string(&path).unwrap();
        // Only the date differs from one run to the next.
        assert_eq!(
            without_date(&live),
            without_date(&captured(fixture.name)),
            "{}",
            fixture.name
        );
    }
}

#[test]
fn the_oracle_reading_our_sdf_reports_the_golden_slacks() {
    let Some(sta) = OpenSta::discover().unwrap() else {
        eprintln!("skipping: OpenSTA is not installed; set OPENSTA_BIN or put `sta` on PATH to run the oracle");
        return;
    };
    eprintln!("running oracle {}", sta.path().display());
    let scratch = Scratch::new("round-trip");
    let tolerance = Tolerance {
        ps: 0.001,
        ff: 0.001,
    };
    for fixture in fixtures::lumped() {
        let (netlist, timing) = analyzed(fixture);
        let text = sdf::write(&netlist, &timing.annotations).unwrap();
        let path = scratch.file(&format!("{}.sdf", fixture.name));
        std::fs::write(&path, &text).unwrap();
        let out = sta.report(&fixture_run(fixture).sdf(&path)).unwrap();
        assert!(out.errors.is_empty(), "{}: {:?}", fixture.name, out.errors);
        // The oracle does not round-trip a hold check whose two ends differ:
        // reading an SDF file it takes the max end, the one its own delay
        // calculation calls the min. `false_reconverge` has one, on ff2/D, so
        // its reference is what the oracle reports from its own SDF file.
        let reference = if fixture.name == "false_reconverge" {
            let own = data_dir().join(format!("{}.sdf", fixture.name));
            sta.report(&fixture_run(fixture).sdf(&own)).unwrap().report
        } else {
            golden(fixture)
        };
        let diffs = compare(&out.report, &reference, tolerance);
        assert!(diffs.is_empty(), "{}: {diffs}", fixture.name);
    }

    // Negative control: one delay changed by hand moves the slacks it is on.
    let fixture = fixtures::ALL
        .iter()
        .find(|f| f.name == "reg_to_reg")
        .unwrap();
    let (netlist, timing) = analyzed(fixture);
    let text = sdf::write(&netlist, &timing.annotations).unwrap().replacen(
        "(IOPATH A Z (21.515000::21.515000) (21.515000::21.515000))",
        "(IOPATH A Z (50.000000::50.000000) (50.000000::50.000000))",
        1,
    );
    assert!(text.contains("(IOPATH A Z (50.000000::50.000000)"));
    let path = scratch.file("changed.sdf");
    std::fs::write(&path, &text).unwrap();
    let out = sta.report(&fixture_run(fixture).sdf(&path)).unwrap();
    assert!(out.errors.is_empty(), "{:?}", out.errors);
    let diffs = compare(&out.report, &golden(fixture), tolerance);
    assert!(!diffs.is_empty(), "a changed delay must show");
    let slack = |report: &TimingReport, analysis| {
        report
            .endpoints
            .iter()
            .find(|e| e.pin == "ff2/D" && e.analysis == analysis)
            .unwrap()
            .slack_ps
    };
    // The buffer before ff2/D takes 28.485 ps longer: the setup slack to
    // ff2/D loses as much, the hold slack gains it.
    assert!(
        (slack(&out.report, Analysis::Max) - slack(&golden(fixture), Analysis::Max) + 28.485).abs()
            < 0.01
    );
    assert!(
        (slack(&out.report, Analysis::Min) - slack(&golden(fixture), Analysis::Min) - 28.485).abs()
            < 0.01
    );
}

fn without_date(text: &str) -> String {
    text.lines()
        .filter(|line| !line.trim_start().starts_with("(DATE "))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `(min::max)`: the min end and the max end, `None` where left empty.
type Triple = [Option<f64>; 2];

/// One `IOPATH`, `INTERCONNECT`, `SETUP`, `HOLD`, `RECOVERY` or `REMOVAL`
/// entry.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
    kind: String,
    /// The instance, or the empty string for the module's own `CELL`.
    instance: String,
    /// The ports: input and output for a delay, data and clock for a check.
    ports: Vec<String>,
    /// The edge before each port: `posedge`, `negedge` or none.
    edges: Vec<String>,
    /// One triple per output edge, or the one triple of a check.
    values: Vec<Triple>,
}

/// An SDF file as far as these tests read it.
#[derive(Debug, Default)]
struct Sdf {
    design: String,
    header: Vec<String>,
    timescale: String,
    entries: Vec<Entry>,
}

impl Sdf {
    fn parse(text: &str) -> Self {
        let forms = sexprs(text);
        let [Expr::List(delayfile)] = forms.as_slice() else {
            panic!("one DELAYFILE")
        };
        let mut file = Self::default();
        for item in delayfile {
            let Expr::List(items) = item else {
                continue;
            };
            let [Expr::Atom(key), rest @ ..] = items.as_slice() else {
                continue;
            };
            match key.as_str() {
                "CELL" => {
                    let cell = Expr::List(rest.to_vec());
                    let instance = cell
                        .items("INSTANCE")
                        .and_then(|items| items.first())
                        .and_then(Expr::atom)
                        .unwrap_or_default()
                        .to_owned();
                    for group in rest {
                        if let Expr::List(group) = group {
                            file.entries.extend(read_entries(group, &instance));
                        }
                    }
                }
                "DESIGN" => {
                    file.design = rest
                        .first()
                        .and_then(Expr::atom)
                        .unwrap_or_default()
                        .to_owned();
                }
                "TIMESCALE" => {
                    file.timescale = rest
                        .iter()
                        .filter_map(Expr::atom)
                        .collect::<Vec<_>>()
                        .join("");
                }
                _ => {}
            }
            if key != "CELL" {
                file.header.push(key.clone());
            }
        }
        file
    }
}

/// The `IOPATH` and `INTERCONNECT` entries of a `DELAY` section and the
/// entries of a `TIMINGCHECK` one: `SETUP`, `HOLD`, `RECOVERY` and `REMOVAL`.
fn read_entries(section: &[Expr], instance: &str) -> Vec<Entry> {
    let [Expr::Atom(kind), rest @ ..] = section else {
        return Vec::new();
    };
    let entries = match kind.as_str() {
        // The delays of a `DELAY` section sit in its `ABSOLUTE` group.
        "DELAY" => rest
            .iter()
            .find_map(|item| match item {
                Expr::List(items) if items.first().and_then(Expr::atom) == Some("ABSOLUTE") => {
                    Some(&items[1..])
                }
                _ => None,
            })
            .unwrap_or(rest),
        "TIMINGCHECK" => rest,
        _ => return Vec::new(),
    };
    entries
        .iter()
        .filter_map(|entry| {
            let Expr::List(entry) = entry else {
                return None;
            };
            let [Expr::Atom(kind), args @ ..] = entry.as_slice() else {
                return None;
            };
            assert!(
                matches!(
                    kind.as_str(),
                    "IOPATH" | "INTERCONNECT" | "SETUP" | "HOLD" | "RECOVERY" | "REMOVAL"
                ),
                "cannot read {entry:?}"
            );
            Some(Entry {
                kind: kind.clone(),
                instance: instance.to_owned(),
                ..read_entry(args)
            })
        })
        .collect()
}

impl Expr {
    fn atom(&self) -> Option<&str> {
        match self {
            Self::Atom(text) => Some(text),
            Self::List(_) => None,
        }
    }

    /// The arguments of each `(key ...)` group of a list.
    fn items(&self, key: &str) -> Option<&[Expr]> {
        let Self::List(items) = self else {
            return None;
        };
        items.iter().find_map(|item| match item {
            Self::List(items) if items.first().and_then(Expr::atom) == Some(key) => {
                Some(&items[1..])
            }
            _ => None,
        })
    }
}

/// The ports, the edges and the triples of an entry.
fn read_entry(args: &[Expr]) -> Entry {
    let mut entry = Entry {
        kind: String::new(),
        instance: String::new(),
        ports: Vec::new(),
        edges: Vec::new(),
        values: Vec::new(),
    };
    for arg in args {
        match arg {
            Expr::List(items) => match triple(items) {
                Some(value) => entry.values.push(value),
                None => match (
                    items.first().and_then(Expr::atom),
                    items.get(1).and_then(Expr::atom),
                ) {
                    (Some(edge @ ("posedge" | "negedge")), Some(port)) => {
                        entry.ports.push(port.to_owned());
                        entry.edges.push(edge.to_owned());
                    }
                    _ => panic!("cannot read {items:?}"),
                },
            },
            Expr::Atom(port) => {
                entry.ports.push(port.clone());
                entry.edges.push(String::new());
            }
        }
    }
    entry
}

/// The two ends of `(min:typ:max)`, or of `()`, a list that is not one.
fn triple(items: &[Expr]) -> Option<Triple> {
    if items.is_empty() {
        return Some([None, None]);
    }
    let mut fields: Vec<Vec<&str>> = vec![Vec::new()];
    for item in items {
        let text = item.atom()?;
        if text == ":" {
            fields.push(Vec::new());
        } else {
            fields.last_mut().unwrap().push(text);
        }
    }
    if fields.len() != 3 {
        return None;
    }
    let parse = |field: &[&str]| match field {
        [] => Some(None),
        [text] => text.parse::<f64>().ok().map(Some),
        _ => None,
    };
    Some([parse(&fields[0])?, parse(&fields[2])?])
}

/// The top-level lists of an SDF file.
fn sexprs(text: &str) -> Vec<Expr> {
    let mut stack: Vec<Vec<Expr>> = vec![Vec::new()];
    let mut token = String::new();
    let chars: Vec<char> = text.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        at += 1;
        match c {
            '/' if chars.get(at) == Some(&'/') => {
                while at < chars.len() && chars[at] != '\n' {
                    at += 1;
                }
            }
            '"' => {
                token.clear();
                while at < chars.len() && chars[at] != '"' {
                    let c = chars[at];
                    at += 1;
                    // A backslash makes the character after it a character
                    // of the string.
                    token.push(if c == '\\' {
                        let escaped = chars[at];
                        at += 1;
                        escaped
                    } else {
                        c
                    });
                }
                at += 1;
                stack
                    .last_mut()
                    .unwrap()
                    .push(Expr::Atom(std::mem::take(&mut token)));
            }
            '(' | ')' => {
                flush(&mut stack, &mut token);
                if c == '(' {
                    stack.push(Vec::new());
                } else {
                    let list = stack.pop().expect("one `)` per `(`");
                    stack.last_mut().unwrap().push(Expr::List(list));
                }
            }
            ':' => {
                flush(&mut stack, &mut token);
                stack.last_mut().unwrap().push(Expr::Atom(":".to_owned()));
            }
            c if c.is_whitespace() => flush(&mut stack, &mut token),
            _ => token.push(c),
        }
    }
    flush(&mut stack, &mut token);
    stack.pop().expect("every `(` closed")
}

fn flush(stack: &mut [Vec<Expr>], token: &mut String) {
    if !token.is_empty() {
        stack
            .last_mut()
            .unwrap()
            .push(Expr::Atom(std::mem::take(token)));
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Expr {
    List(Vec<Expr>),
    Atom(String),
}
