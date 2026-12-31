#![cfg(feature = "cli")]

//! The `chronos` binary as a user runs it: `report`, `guidance` and `sdf`
//! against the harness examples on the committed fixtures, its options, its
//! exit status and its diagnostics.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use chronos_harness::fixtures::{self, Fixture};
use chronos_harness::guidance::GuidanceReport;
use chronos_harness::report::{Analysis, TimingReport};
use serde_json::Value;

const COMMANDS: [&str; 3] = ["report", "guidance", "sdf"];
const WIRE_MODEL_NAMES: [&str; 6] = [
    "elmore",
    "two-moment",
    "two-moment-ramp",
    "effective-capacitance",
    "effective-capacitance-ramp",
    "effective-capacitance-ramp-wire",
];

fn chronos(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_chronos"))
        .args(args)
        .output()
        .expect("chronos runs")
}

/// The stdout of a run of a harness example, which is what `chronos` is
/// compared with.
fn example(name: &str, args: &[&str]) -> Vec<u8> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../Cargo.toml");
    let output = Command::new(env!("CARGO"))
        .args(["run", "--quiet", "--manifest-path"])
        .arg(manifest)
        .args(["-p", "chronos-harness", "--example", name, "--"])
        .args(args)
        .output()
        .expect("cargo runs");
    assert!(output.status.success(), "{name} {args:?}: {output:?}");
    output.stdout
}

fn text(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 path")
}

/// The four files of a run, as `--liberty` and the other options take them.
struct Files {
    liberty: PathBuf,
    verilog: PathBuf,
    sdc: PathBuf,
    spef: Option<PathBuf>,
}

impl Files {
    fn of(fixture: &Fixture) -> Self {
        Self {
            liberty: fixtures::cells(),
            verilog: fixture.verilog(),
            sdc: fixture.sdc(),
            spef: fixture.spef(),
        }
    }

    fn run(&self, command: &str, extra: &[&str]) -> Output {
        let mut args = vec![
            command,
            "--liberty",
            text(&self.liberty),
            "--verilog",
            text(&self.verilog),
            "--sdc",
            text(&self.sdc),
        ];
        if let Some(spef) = &self.spef {
            args.extend(["--spef", text(spef)]);
        }
        args.extend(extra);
        chronos(&args)
    }
}

fn fixture(name: &str) -> &'static Fixture {
    fixtures::by_name(name).expect("a committed fixture")
}

#[track_caller]
fn stdout_of(output: Output) -> Vec<u8> {
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    output.stdout
}

fn json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).expect("one JSON document")
}

/// An empty directory for the files one test writes.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

fn write(dir: &Path, name: &str, contents: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, contents).expect("a scratch file");
    path
}

#[test]
fn defaults_match_the_harness_examples() {
    for name in ["inv_chain", "rc_pipeline"] {
        let files = Files::of(fixture(name));
        assert_eq!(files.spef.is_some(), name == "rc_pipeline");
        for (command, reference) in [
            ("report", "chronos_report"),
            ("guidance", "chronos_guidance"),
        ] {
            let ours = stdout_of(files.run(command, &[]));
            let theirs = example(reference, &[name]);
            assert_eq!(json(&ours), json(&theirs), "{command} {name}");
        }
        let ours = stdout_of(files.run("sdf", &[]));
        assert_eq!(ours, example("chronos_sdf", &[name]), "sdf {name}");
    }
}

#[test]
fn a_negative_slack_is_a_result() {
    let output = Files::of(fixture("inv_chain")).run("report", &[]);
    let report = json(&stdout_of(output));
    assert_eq!(report["worst_negative_slack_ps"], -117.432);
}

#[test]
fn total_negative_slack_sums_the_displayed_endpoints() {
    let mut files = Files::of(fixture("comb_mux_adder"));
    let sdc = std::fs::read_to_string(&files.sdc).unwrap();
    files.sdc = write(
        &scratch("slack"),
        "fractional.sdc",
        &sdc.replace("set_output_delay 60 ", "set_output_delay 60.00004 "),
    );
    let output = stdout_of(files.run("report", &[]));
    let report = TimingReport::from_json(std::str::from_utf8(&output).unwrap()).unwrap();
    report.validate().unwrap();
    let negative: Vec<_> = report
        .endpoints
        .iter()
        .map(|e| e.slack_ps)
        .filter(|slack| *slack < 0.0)
        .collect();
    assert_eq!(negative, [-90.05, -106.2]);
    assert_eq!(report.total_negative_slack_ps, -196.25);
}

#[test]
fn total_negative_slack_on_a_wide_bus_survives_json_round_trip() {
    let dir = scratch("wide_bus");
    let files = Files {
        liberty: fixtures::cells(),
        verilog: write(
            &dir,
            "many.v",
            "module many(a,z);
               input [1023:0] a;
               output [1023:0] z;
               assign z = a;
             endmodule",
        ),
        sdc: write(
            &dir,
            "many.sdc",
            "create_clock -name vclk -period 100
             set_input_delay 0 -clock vclk [all_inputs]
             set_input_transition 20 [all_inputs]
             set_output_delay -max 100100.1234 -clock vclk [all_outputs]
             set_output_delay -min 0 -clock vclk [all_outputs]",
        ),
        spef: None,
    };
    let output = stdout_of(files.run("report", &[]));
    let report = TimingReport::from_json(std::str::from_utf8(&output).unwrap()).unwrap();
    report.validate().unwrap();
    assert_eq!(report.total_negative_slack_ps, -102_400_126.361_6);
}

#[test]
fn latch_borrow_and_limit_use_four_decimals() {
    let data =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../chronos-harness/tests/data/opensta/latches");
    let sdc = std::fs::read_to_string(data.join("latches.sdc")).unwrap();
    let sdc = sdc
        .replace("set_input_delay 1 ", "set_input_delay 1.123456 ")
        .replace("50 90", "50 90.123456");
    let files = Files {
        liberty: data.join("latches.lib"),
        verilog: data.join("latches.v"),
        sdc: write(&scratch("latches"), "latches.sdc", &sdc),
        spef: None,
    };
    let output = stdout_of(files.run("report", &[]));
    let report = TimingReport::from_json(std::str::from_utf8(&output).unwrap()).unwrap();
    let borrow = report
        .paths
        .iter()
        .flat_map(|path| &path.borrows)
        .find(|borrow| borrow.pin == "l2/D")
        .unwrap();
    assert_eq!(borrow.borrowed_ps, 12.1235);
    assert_eq!(borrow.limit_ps, 40.1235);
}

#[test]
fn macro_model_runs_from_the_chronos_package() {
    let out = scratch("macro-model");
    let result = Command::new(env!("CARGO"))
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join(".."))
        .args([
            "run",
            "-q",
            "-p",
            "chronos",
            "--bin",
            "chronos",
            "--",
            "macro-model",
            "--liberty",
            "fixtures/chronos_test_stdcells.lib",
            "--verilog",
            "fixtures/rc_pipeline/rc_pipeline.v",
            "--sdc",
            "fixtures/rc_pipeline/rc_pipeline.sdc",
            "--spef",
            "fixtures/rc_pipeline/rc_pipeline.spef",
            "--slews",
            "10,20,30,40",
            "--loads",
            "1,2,3,4,5,10",
            "--out",
        ])
        .arg(&out)
        .output()
        .unwrap();
    // Cargo can emit manifest warnings on stderr even with -q.
    assert!(result.status.success(), "{result:?}");
    let stdout = String::from_utf8(result.stdout).unwrap();
    for name in [
        "rc_pipeline_min.lib",
        "rc_pipeline_max.lib",
        "rc_pipeline_summary.json",
    ] {
        let path = out.join(name);
        assert!(stdout.lines().any(|line| line == text(&path)));
        assert!(path.metadata().unwrap().len() > 0);
    }
}

#[test]
fn wire_models_match_the_harness_example() {
    let files = Files::of(fixture("rc_pipeline"));
    let elmore = json(&stdout_of(files.run("report", &[])));
    for model in WIRE_MODEL_NAMES {
        let ours = json(&stdout_of(files.run("report", &["--wire-model", model])));
        let theirs = example("chronos_report", &["rc_pipeline", "--wire-model", model]);
        assert_eq!(ours, json(&theirs), "{model}");
        assert_eq!(ours == elmore, model == "elmore", "{model}");
    }
}

#[test]
fn clock_reconvergence_credit_can_be_left_out() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../chronos-harness/tests/data/opensta/clock_tree");
    let files = Files {
        liberty: fixtures::cells(),
        verilog: data.join("clock_tree.v"),
        sdc: data.join("clock_tree.sdc"),
        spef: None,
    };
    for (extra, slack) in [
        (&[][..], -39.0931),
        (&["--no-clock-reconvergence"][..], -41.0181),
    ] {
        let output = stdout_of(files.run("report", extra));
        let report = TimingReport::from_json(std::str::from_utf8(&output).unwrap()).unwrap();
        let check = report
            .endpoints
            .iter()
            .find(|e| e.pin == "ff_c/D" && e.analysis == Analysis::Max)
            .expect("the max check at ff_c/D");
        assert_eq!(check.slack_ps, slack, "{extra:?}");
    }
}

#[test]
fn out_writes_the_document_of_stdout() {
    let dir = scratch("out");
    let files = Files::of(fixture("rc_pipeline"));
    for command in COMMANDS {
        let path = dir.join(command);
        let quiet = stdout_of(files.run(command, &["--out", text(&path)]));
        assert!(quiet.is_empty(), "{command}");
        let printed = stdout_of(files.run(command, &[]));
        assert_eq!(std::fs::read(&path).unwrap(), printed, "{command}");
    }
}

#[track_caller]
fn fails(output: Output, needles: &[&str]) {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    for needle in needles {
        assert!(stderr.contains(needle), "no {needle:?} in: {stderr}");
    }
}

#[test]
fn top_selects_a_module() {
    let dir = scratch("top");
    let mut files = Files::of(fixture("inv_chain"));
    let chain = std::fs::read_to_string(&files.verilog).unwrap();
    let other =
        "module other (a, z);\n  input a;\n  output z;\n  INV u (.A(a), .ZN(z));\nendmodule\n";
    files.verilog = write(&dir, "two.v", &format!("{other}{chain}"));
    files.sdc = write(&dir, "empty.sdc", "");

    let design = |extra: &[&str]| json(&stdout_of(files.run("report", extra)))["design"].clone();
    assert_eq!(design(&[]), "other");
    assert_eq!(design(&["--top", "inv_chain"]), "inv_chain");
    for command in COMMANDS {
        let output = files.run(command, &["--top", "absent"]);
        fails(output, &["no module \"absent\"", text(&files.verilog)]);
    }
}

#[test]
fn syntax_errors_name_the_file_line_and_column() {
    let dir = scratch("syntax");
    let good = || Files::of(fixture("rc_pipeline"));
    let cases = [
        ("bad.lib", "library (x) {\n  oops\n", ":3:1: "),
        ("bad.v", "module m (a);\n  input a\nendmodule\n", ":3:1: "),
        ("bad.sdc", "\ncreate_clock [\n", ":2:14: "),
        ("bad.spef", "*SPEF \"x\"\nnonsense\n", ":2:1: "),
    ];
    for (name, contents, position) in cases {
        let path = write(&dir, name, contents);
        let mut files = good();
        match name {
            "bad.lib" => files.liberty = path.clone(),
            "bad.v" => files.verilog = path.clone(),
            "bad.sdc" => files.sdc = path.clone(),
            _ => files.spef = Some(path.clone()),
        }
        for command in COMMANDS {
            let expected = format!("chronos: {}{position}", path.display());
            fails(files.run(command, &[]), &[&expected]);
        }
    }
}

#[test]
fn semantic_and_io_errors_name_the_file_or_object() {
    let dir = scratch("semantic");
    let good = || Files::of(fixture("rc_pipeline"));

    let mut files = good();
    files.liberty = write(&dir, "empty.lib", "cell (x) {\n}\n");
    let expected = format!("{}:1:1: no library group", files.liberty.display());
    fails(files.run("report", &[]), &[&expected]);

    let mut files = good();
    files.verilog = write(
        &dir,
        "cell.v",
        "module m (a);\n  input a;\n  NOPE u (.A(a));\nendmodule\n",
    );
    let expected = format!("{}:3:3: no cell \"NOPE\"", files.verilog.display());
    fails(files.run("report", &[]), &[&expected]);

    let mut files = good();
    files.sdc = write(&dir, "command.sdc", "set_propagated_nonsense 1\n");
    let expected = format!("{}:1:1: unknown command", files.sdc.display());
    for command in COMMANDS {
        let out = dir.join("never");
        fails(
            files.run(command, &["--out", text(&out)]),
            &[&expected, "set_propagated_nonsense"],
        );
        assert!(!out.exists(), "{command} wrote a report");
    }

    let mut files = good();
    let spef = std::fs::read_to_string(files.spef.as_ref().unwrap()).unwrap();
    files.spef = Some(write(&dir, "net.spef", &spef));
    files.verilog = fixture("inv_chain").verilog();
    files.sdc = fixture("inv_chain").sdc();
    let path = files.spef.clone().unwrap();
    fails(files.run("report", &[]), &[text(&path), "net"]);

    let mut files = good();
    files.sdc = dir.join("absent.sdc");
    fails(files.run("report", &[]), &[text(&files.sdc)]);
}

#[test]
fn negative_loads_name_the_sdc() {
    let mut files = Files::of(fixture("inv_chain"));
    let sdc = std::fs::read_to_string(&files.sdc).unwrap();
    let dir = scratch("negative-load");
    for (original, negative, object) in [
        (
            "set_load 4 [get_nets n1]",
            "set_load -3 [get_nets n1]",
            "n1",
        ),
        ("set_load -pin_load 10", "set_load -pin_load -3", "out1"),
    ] {
        files.sdc = write(&dir, "load.sdc", &sdc.replace(original, negative));
        let expected = format!("chronos: {}: ", files.sdc.display());
        for command in COMMANDS {
            fails(
                files.run(command, &[]),
                &[&expected, object, "negative", "-3 fF"],
            );
        }
    }
}

#[test]
fn negative_pin_capacitance_names_liberty_when_the_source_is_unique() {
    let mut files = Files::of(fixture("inv_chain"));
    let dir = scratch("negative-pin");
    let liberty = std::fs::read_to_string(&files.liberty).unwrap();
    files.liberty = write(
        &dir,
        "pin.lib",
        &liberty.replacen("capacitance : 2.0;", "capacitance : -3.0;", 1),
    );
    let expected = format!("chronos: {}: pin load at", files.liberty.display());
    fails(files.run("report", &[]), &[&expected, "u1/A", "-3 fF"]);

    let sdc = std::fs::read_to_string(&files.sdc).unwrap();
    files.sdc = write(
        &dir,
        "port.sdc",
        &sdc.replace("set_load -pin_load 10", "set_load -pin_load -3"),
    );
    fails(
        files.run("report", &[]),
        &["chronos: pin load at", "u1/A", "-3 fF"],
    );
}

#[test]
fn a_missing_capture_clock_names_the_check() {
    let mut files = Files::of(fixture("reg_to_reg"));
    files.sdc = write(&scratch("missing-clock"), "empty.sdc", "");
    let output = files.run("report", &[]);
    fails(
        output,
        &["chronos: no clock reaches", "clock pin of the check at"],
    );
}

#[test]
fn bad_options_and_a_failed_write_are_errors() {
    let files = Files::of(fixture("inv_chain"));
    for command in COMMANDS {
        fails(files.run(command, &["--bogus"]), &["--bogus", "usage:"]);
        fails(files.run(command, &["--out"]), &["--out needs a file"]);
        fails(chronos(&[command]), &["--liberty, --verilog and --sdc"]);
        let out = scratch("write").join("absent/out");
        fails(files.run(command, &["--out", text(&out)]), &[text(&out)]);
    }
    let unknown_model = format!(
        "unknown wire model \"spice\": {}\n",
        WIRE_MODEL_NAMES.join(", ")
    );
    for command in ["report", "guidance"] {
        fails(
            files.run(command, &["--wire-model", "spice"]),
            &[&unknown_model],
        );
    }
    for extra in [
        &["--no-clock-reconvergence"][..],
        &["--wire-model", "elmore"],
        &["--corner", "a=b"],
        &["--corner-spef", "a=b"],
        &["--corner-reports"],
        &["--threads", "2"],
    ] {
        fails(files.run("sdf", extra), &["unknown argument"]);
    }
}

/// The three corners of `rc_pipeline` (`fixtures/README.md`, Corners).
fn three_corners() -> [(&'static str, PathBuf, PathBuf); 3] {
    let cells = fixtures::cells();
    let corners = cells
        .parent()
        .expect("a fixtures directory")
        .join("corners");
    [
        (
            "typical",
            cells,
            fixture("rc_pipeline").spef().expect("a SPEF file"),
        ),
        (
            "slow",
            corners.join("chronos_test_stdcells.slow.lib"),
            corners.join("rc_pipeline.slow.spef"),
        ),
        (
            "fast",
            corners.join("chronos_test_stdcells.fast.lib"),
            corners.join("rc_pipeline.fast.spef"),
        ),
    ]
}

/// `report` of `rc_pipeline` with `corners`, as `name=file` arguments in the
/// order given.
fn corner_report(corners: &[(&str, PathBuf, PathBuf)], extra: &[&str]) -> Output {
    corner_run("report", corners, extra)
}

/// [`corner_report`] for `command`.
fn corner_run(command: &str, corners: &[(&str, PathBuf, PathBuf)], extra: &[&str]) -> Output {
    let fixture = fixture("rc_pipeline");
    let (verilog, sdc) = (fixture.verilog(), fixture.sdc());
    let mut args: Vec<String> = [command, "--verilog", text(&verilog), "--sdc", text(&sdc)]
        .map(str::to_owned)
        .into();
    for (name, liberty, spef) in corners {
        args.extend(["--corner".to_owned(), format!("{name}={}", text(liberty))]);
        args.extend(["--corner-spef".to_owned(), format!("{name}={}", text(spef))]);
    }
    args.extend(extra.iter().map(|&arg| arg.to_owned()));
    chronos(&args.iter().map(String::as_str).collect::<Vec<_>>())
}

/// Every order of three corners.
const ORDERS: [[usize; 3]; 6] = [
    [0, 1, 2],
    [0, 2, 1],
    [1, 0, 2],
    [1, 2, 0],
    [2, 0, 1],
    [2, 1, 0],
];

#[test]
fn three_corners_agree_with_three_single_runs() {
    let corners = three_corners();
    let merged = json(&stdout_of(corner_report(&corners, &["--corner-reports"])));

    // The least slack at each endpoint and analysis over the single runs,
    // and the corners that give it.
    let mut least: std::collections::BTreeMap<(String, String), (f64, Vec<&str>)> =
        Default::default();
    for (name, liberty, spef) in &corners {
        let files = Files {
            liberty: liberty.clone(),
            spef: Some(spef.clone()),
            ..Files::of(fixture("rc_pipeline"))
        };
        let single = json(&stdout_of(files.run("report", &[])));
        let own = merged["reports"]
            .as_array()
            .expect("the corner reports")
            .iter()
            .find(|report| report["corner"] == *name)
            .expect("a report of each corner");
        assert_eq!(own["report"], single, "{name}");
        for endpoint in single["endpoints"].as_array().expect("endpoints") {
            let key = (
                endpoint["pin"].to_string(),
                endpoint["analysis"].to_string(),
            );
            let slack = endpoint["slack_ps"].as_f64().expect("a slack");
            let entry = least.entry(key).or_insert((slack, Vec::new()));
            if slack < entry.0 {
                *entry = (slack, Vec::new());
            }
            if slack == entry.0 {
                entry.1.push(name);
            }
        }
    }

    // A single run keeps the worst check of an endpoint and analysis, so the
    // merged rows are reduced over their checks to compare.
    let mut rows: std::collections::BTreeMap<(String, String), (f64, String)> = Default::default();
    for row in merged["rows"].as_array().expect("rows") {
        let key = (row["endpoint"].to_string(), row["analysis"].to_string());
        let slack = row["slack_ps"].as_f64().expect("a slack");
        let corner = row["corner"].as_str().expect("a corner").to_owned();
        let entry = rows.entry(key).or_insert((slack, corner.clone()));
        if slack < entry.0 {
            *entry = (slack, corner);
        }
    }
    assert!(!rows.is_empty());
    assert_eq!(
        rows.keys().collect::<Vec<_>>(),
        least.keys().collect::<Vec<_>>()
    );
    for (key, (slack, corner)) in &rows {
        let (single, winners) = &least[key];
        assert_eq!(slack, single, "{key:?}");
        assert!(winners.contains(&corner.as_str()), "{key:?}: {corner}");
    }
    assert_eq!(
        merged["corners"],
        serde_json::json!(["fast", "slow", "typical"])
    );
}

#[test]
fn corner_output_does_not_depend_on_order_or_threads() {
    let corners = three_corners();
    for (command, reports) in [
        ("report", &[][..]),
        ("report", &["--corner-reports"][..]),
        ("guidance", &[][..]),
        ("guidance", &["--corner-reports"][..]),
    ] {
        let expected = stdout_of(corner_run(command, &corners, reports));
        assert_eq!(json(&expected)["reports"].is_null(), reports.is_empty());
        for order in ORDERS {
            let ordered = order.map(|index| corners[index].clone());
            for threads in ["1", "2", "8"] {
                let mut extra = reports.to_vec();
                extra.extend(["--threads", threads]);
                let output = stdout_of(corner_run(command, &ordered, &extra));
                assert!(
                    output == expected,
                    "{command} {order:?} at {threads} threads"
                );
            }
        }
    }
}

#[test]
fn a_bad_corner_file_names_the_corner_in_any_order() {
    let dir = scratch("bad_corners");
    let good = three_corners();
    let cells = std::fs::read_to_string(fixtures::cells()).expect("the cells");
    let replaced = |name: &str, from: &str, to: &str| {
        assert!(cells.contains(from), "{from}");
        write(&dir, name, &cells.replace(from, to))
    };
    let missing = dir.join("missing.lib");
    let unparsable = write(&dir, "unparsable.lib", "library (x) {");
    let unlinked = replaced("unlinked.lib", "cell (", "cell (OTHER_");
    let other_units = replaced("units.lib", "time_unit : \"1ps\"", "time_unit : \"1ns\"");
    let other_arcs = replaced(
        "arcs.lib",
        "timing_type : hold_rising",
        "timing_type : hold_falling",
    );
    let bad_spef = write(&dir, "bad.spef", "*SPEF nonsense");

    // Each case spoils the corner `slow`, and the last two `typical` too.
    let spoiled = |liberty: &Path| {
        let mut corners = good.clone();
        corners[1].1 = liberty.to_owned();
        corners
    };
    let mut cases = vec![
        (spoiled(&missing), "missing.lib"),
        (spoiled(&unparsable), "unparsable.lib"),
        (spoiled(&unlinked), "unlinked.lib"),
        (spoiled(&other_units), "units.lib"),
        (spoiled(&other_arcs), "arcs.lib"),
    ];
    let mut corners = good.clone();
    corners[1].2 = bad_spef;
    cases.push((corners, "bad.spef"));
    let mut corners = spoiled(&unparsable);
    corners[0].1 = missing.clone();
    cases.push((corners, "unparsable.lib"));

    let commands = ["report", "guidance"];
    for (command, (corners, file)) in commands
        .iter()
        .flat_map(|command| cases.iter().map(move |case| (command, case)))
    {
        let first = corner_run(command, corners, &[]);
        let message = String::from_utf8_lossy(&first.stderr).into_owned();
        assert!(message.contains("\"slow\""), "{message}");
        assert!(message.contains(file), "{message}");
        for order in ORDERS {
            let ordered = order.map(|index| corners[index].clone());
            for threads in ["1", "2", "8"] {
                let output = corner_run(command, &ordered, &["--threads", threads]);
                assert_eq!(output.status.code(), Some(1), "{file}");
                assert!(output.stdout.is_empty(), "{file}");
                assert_eq!(String::from_utf8_lossy(&output.stderr), message);
            }
        }
    }
}

#[test]
fn bad_corner_options_are_errors() {
    for command in ["report", "guidance"] {
        bad_corner_options(command);
    }
}

fn bad_corner_options(command: &str) {
    let corner_report =
        |corners: &[(&str, PathBuf, PathBuf)], extra: &[&str]| corner_run(command, corners, extra);
    let corners = three_corners();
    let twice = [corners[0].clone(), corners[0].clone()];
    fails(corner_report(&twice, &[]), &["twice", "typical"]);
    for threads in ["0", "many", "-1"] {
        fails(
            corner_report(&corners, &["--threads", threads]),
            &["--threads", threads],
        );
    }
    fails(
        corner_report(&corners, &["--corner", "nameless"]),
        &["<name>=<file>", "nameless"],
    );
    // Of two malformed values, the same one is named in either order.
    let message = |first: &str, second: &str| {
        let output = corner_report(&corners, &["--corner", first, "--corner", second]);
        assert_eq!(output.status.code(), Some(1));
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    assert_eq!(message("fast=", "=lib.lib"), message("=lib.lib", "fast="));
    fails(
        corner_report(&corners, &["--corner-spef", "other=x.spef"]),
        &["other", "no --corner"],
    );
    fails(
        corner_report(&corners, &["--liberty", "x.lib"]),
        &["--corner takes the place of --liberty"],
    );
    fails(
        corner_report(&corners, &["--spef", "x.spef"]),
        &["--corner takes the place of --liberty"],
    );
    for extra in [
        &["--threads", "2"][..],
        &["--corner-reports"],
        &["--corner-spef", "a=b"],
    ] {
        fails(
            Files::of(fixture("rc_pipeline")).run(command, extra),
            &["need --corner"],
        );
    }
}

/// `report` of the files at two corners, `a` at `a` and `b` at `b`.
fn two_corners(a: &Path, b: &Path, verilog: &Path, sdc: &Path, extra: &[&str]) -> Output {
    let (a, b) = (format!("a={}", text(a)), format!("b={}", text(b)));
    let mut args = vec!["report", "--corner", &a, "--corner", &b];
    args.extend(["--verilog", text(verilog), "--sdc", text(sdc)]);
    args.extend(extra);
    chronos(&args)
}

#[test]
fn a_corner_resolves_the_driving_cells_with_its_own_library() {
    let dir = scratch("corner_driving_pin");
    let data = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../chronos-harness/tests/data/opensta/driving_cell");
    let cells = std::fs::read_to_string(data.join("driving_cell.lib")).expect("the cells");
    // Corner `b` declares NAND2X/B ahead of NAND2X/A, the tables unchanged,
    // so the default `-from_pin` of the driving cell is another one.
    let nand = cells.find("cell ( NAND2X )").expect("the cell");
    let at = |name: &str| nand + cells[nand..].find(name).expect("a pin");
    let (a, b, zn) = (at("pin ( A )"), at("pin ( B )"), at("pin ( ZN )"));
    let swapped = format!(
        "{}{}{}{}",
        &cells[..a],
        &cells[b..zn],
        &cells[a..b],
        &cells[zn..]
    );
    let swapped = write(&dir, "swapped.lib", &swapped);
    fails(
        two_corners(
            &data.join("driving_cell.lib"),
            &swapped,
            &data.join("driving_cell.v"),
            &data.join("driving_cell.sdc"),
            &["--corner-reports"],
        ),
        &["corner \"b\"", "swapped.lib", "pin order"],
    );
}

#[test]
fn a_corner_that_elaborates_another_hierarchy_is_an_error() {
    let dir = scratch("corner_hierarchy");
    let cells = std::fs::read_to_string(fixtures::cells()).expect("the cells");
    // The corner `a` has no cell BUF, so the module of that name is used.
    assert!(cells.contains("cell ( BUF )") || cells.contains("cell (BUF)"));
    let without = cells
        .replace("cell ( BUF )", "cell ( OTHER )")
        .replace("cell (BUF)", "cell (OTHER)");
    let without = write(&dir, "without.lib", &without);
    let verilog = write(
        &dir,
        "top.v",
        "module BUF (A, Z);\n  input A;\n  output Z;\n  wire n;\n  INV i1 (.A(A), .ZN(n));\n  \
         INV i2 (.A(n), .ZN(Z));\nendmodule\nmodule top (din, dout);\n  input din;\n  \
         output dout;\n  BUF u (.A(din), .Z(dout));\nendmodule\n",
    );
    let sdc = write(
        &dir,
        "top.sdc",
        "create_clock -name vclk -period 100\nset_input_delay 0 -clock vclk [get_ports din]\n\
         set_input_transition 10 [get_ports din]\nset_output_delay 0 -clock vclk [get_ports dout]\n",
    );
    for (a, b) in [
        (without.as_path(), fixtures::cells()),
        (fixtures::cells().as_path(), without.clone()),
    ] {
        fails(
            two_corners(a, &b, &verilog, &sdc, &["--top", "top"]),
            &["corner \"b\"", "top.v", "other instances"],
        );
    }
}

#[test]
fn a_topology_mismatch_is_stated_against_the_first_corner_on_any_threads() {
    let dir = scratch("corner_arc_order");
    let [(_, cells, _), ..] = three_corners();
    let text_of = std::fs::read_to_string(&cells).expect("the cells");
    // The setup and hold groups of DFF/D.
    let group = |kind: &str| {
        let cell = text_of.find("cell ( DFF )").expect("the flip-flop");
        let at = cell + text_of[cell..].find(kind).expect("a check");
        let start = text_of[..at]
            .rfind("timing ()")
            .or_else(|| text_of[..at].rfind("timing()"));
        let start = start.expect("a timing group");
        let mut depth = 0;
        let mut end = start;
        for (index, byte) in text_of[start..].bytes().enumerate() {
            match byte {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = start + index + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        start..end
    };
    let (setup, hold) = (
        group("timing_type : setup_rising;"),
        group("timing_type : hold_rising;"),
    );
    assert!(setup.end <= hold.start);
    let reversed = format!(
        "{}{}{}{}{}",
        &text_of[..setup.start],
        &text_of[hold.clone()],
        &text_of[setup.end..hold.start],
        &text_of[setup.clone()],
        &text_of[hold.end..]
    );
    let without = format!("{}{}", &text_of[..hold.start], &text_of[hold.end..]);
    let reversed = write(&dir, "reversed.lib", &reversed);
    let without = write(&dir, "without_hold.lib", &without);
    let fixture = fixture("rc_pipeline");
    let (verilog, sdc) = (fixture.verilog(), fixture.sdc());
    let third = format!("c={}", text(&without));
    let run = |threads| {
        let extra = ["--corner", third.as_str(), "--threads", threads];
        let output = two_corners(&cells, &reversed, &verilog, &sdc, &extra);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    let expected = run("1");
    assert!(expected.contains("\"c\""), "{expected}");
    for threads in ["2", "3", "8"] {
        for _ in 0..5 {
            assert_eq!(run(threads), expected, "at {threads} threads");
        }
    }
}

#[test]
fn a_huge_slack_stays_a_number_in_the_merged_rows() {
    let dir = scratch("corner_huge_slack");
    let fixture = fixture("inv_chain");
    let constraints = std::fs::read_to_string(fixture.sdc()).expect("the constraints");
    let from = "set_output_delay 50 ";
    assert!(constraints.contains(from));
    let sdc = write(
        &dir,
        "huge.sdc",
        &constraints.replace(from, "set_output_delay 1e305 "),
    );
    let cells = fixtures::cells();
    let files = Files {
        sdc: sdc.clone(),
        ..Files::of(fixture)
    };
    // The single-corner form stays as it was, and refuses this value.
    fails(files.run("report", &[]), &["disagrees with its path"]);
    let output = two_corners(&cells, &cells, &fixture.verilog(), &sdc, &[]);
    let merged = json(&stdout_of(output));
    let rows = merged["rows"].as_array().expect("rows");
    assert!(rows.iter().all(|row| row["slack_ps"].is_f64()), "{merged}");
    assert!(rows
        .iter()
        .any(|row| row["slack_ps"].as_f64() < Some(-1e304)));
    // A full report rounds as a single-corner run does, and is refused.
    fails(
        two_corners(
            &cells,
            &cells,
            &fixture.verilog(),
            &sdc,
            &["--corner-reports"],
        ),
        &["corner \"a\"", "not a finite number"],
    );
}

#[test]
fn a_corner_rejects_an_unknown_related_pin_on_an_async_arc() {
    let dir = scratch("corner_unknown_related");
    let cells = fixtures::cells();
    let text = std::fs::read_to_string(&cells).unwrap();
    let valid = "timing () {\n        related_pin : \"RN\";";
    assert!(text.contains(valid));
    let fixture = fixture("async_reset");
    for kind in ["clear", "preset"] {
        let extra = format!(
            "timing () {{ related_pin : \"RN_TYPO\"; timing_type : {kind}; }}\n      {valid}"
        );
        let bad = write(&dir, "invalid.lib", &text.replace(valid, &extra));
        for threads in ["1", "8"] {
            fails(
                two_corners(
                    &cells,
                    &bad,
                    &fixture.verilog(),
                    &fixture.sdc(),
                    &["--corner-reports", "--threads", threads],
                ),
                &["corner \"b\"", "invalid.lib", "DFFRN", "RN_TYPO"],
            );
        }
    }
}

#[test]
fn full_report_validation_names_the_failing_corner() {
    let dir = scratch("corner_totals");
    let cells = fixtures::cells();
    let text = std::fs::read_to_string(&cells).unwrap();
    let huge = "\"1e308, 1e308\", \"1e308, 1e308\"";
    let slow = text
        .replace("\"22.8, 38.0\", \"40.8, 56.0\"", huge)
        .replace("\"17.1, 28.5\", \"30.6, 42.0\"", huge);
    let slow = write(&dir, "slow.lib", &slow);
    let verilog = write(
        &dir,
        "parallel.v",
        "module top (a, x, y);
           input a;
           output x, y;
           INV i1 (.A(a), .ZN(x));
           INV i2 (.A(a), .ZN(y));
         endmodule",
    );
    let sdc = write(
        &dir,
        "parallel.sdc",
        "create_clock -name vclk -period 100
         set_input_delay 0 -clock vclk [all_inputs]
         set_input_transition 10 [all_inputs]
         set_output_delay 0 -clock vclk [all_outputs]",
    );
    // The slacks fit in the merged rows, but not in a full report.
    stdout_of(two_corners(&cells, &slow, &verilog, &sdc, &[]));
    fails(
        two_corners(&cells, &slow, &verilog, &sdc, &["--corner-reports"]),
        &["corner \"b\"", "the endpoint", "not a finite number"],
    );
}

#[cfg(target_os = "linux")]
#[test]
fn corners_finish_when_the_os_refuses_worker_threads() {
    let cells = fixtures::cells();
    let fixture = fixture("inv_chain");
    let (verilog, sdc) = (fixture.verilog(), fixture.sdc());
    let expected = stdout_of(two_corners(
        &cells,
        &cells,
        &verilog,
        &sdc,
        &["--corner-reports"],
    ));
    // Limit only the child. An unprivileged process at this limit cannot
    // create another thread during either input reading or analysis.
    let output = Command::new("prlimit")
        .args(["--nproc=1:1", "--", env!("CARGO_BIN_EXE_chronos"), "report"])
        .args(["--corner", &format!("a={}", text(&cells))])
        .args(["--corner", &format!("b={}", text(&cells))])
        .args(["--verilog", text(&verilog), "--sdc", text(&sdc)])
        .args(["--threads", "2", "--corner-reports"])
        .output();
    if let Err(err) = &output {
        if err.kind() == std::io::ErrorKind::NotFound {
            eprintln!("skipping thread limit test: prlimit is unavailable");
            return;
        }
    }
    assert_eq!(stdout_of(output.expect("prlimit runs")), expected);
}

/// A file of the harness's OpenSTA data.
fn opensta(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../chronos-harness/tests/data/opensta")
        .join(name)
}

#[test]
fn a_clock_limit_without_a_json_number_is_refused_in_a_corner_report() {
    let dir = scratch("corner_huge_limit");
    let good = opensta("clock_limits/clock_limits.lib");
    let verilog = opensta("clock_limits/clock_limits.v");
    let sdc = opensta("clock_limits/clock_limits.sdc");
    let cells = std::fs::read_to_string(&good).unwrap();

    // Extrapolating this table overflows at corner `b`.
    let (index, values) = ("index_1 (\"0, 100\")", "\"10, 110\"");
    let start = cells.find("lu_table_template (width)").unwrap();
    let template = &cells[start..start + cells[start..].find('}').unwrap()];
    assert!(
        template.contains(index) && cells.contains(values),
        "{template}"
    );
    let bad = cells
        .replace(template, &template.replace(index, "index_1 (\"0, 1\")"))
        .replace(values, "\"10, 1e308\"");
    let bad = write(&dir, "huge.lib", &bad);
    for threads in ["1", "8"] {
        let extra = ["--corner-reports", "--threads", threads];
        fails(
            two_corners(&good, &bad, &verilog, &sdc, &extra),
            &["corner \"b\"", "limit at", "not a finite number"],
        );
    }

    // Rounding overflows on this finite limit, as in a single-corner run.
    let period = "min_period : 90";
    assert!(cells.contains(period));
    let large = write(
        &dir,
        "large.lib",
        &cells.replace(period, "min_period : 1e305"),
    );
    fails(
        two_corners(&good, &large, &verilog, &sdc, &["--corner-reports"]),
        &[
            "corner \"b\"",
            "limit at \"fa_b/CK\"",
            "not a finite number",
        ],
    );
}

#[test]
fn a_pin_the_library_lacks_names_the_library() {
    let dir = scratch("corner_sdc_pin_fault");
    let good = fixtures::cells();
    let verilog = write(
        &dir,
        "partial.v",
        "module top (a, z);\n  input a;\n  output z;\n  NAND2 u (.A(a), .ZN(z));\nendmodule\n",
    );
    let sdc = write(
        &dir,
        "partial.sdc",
        "set_disable_timing -from B -to ZN [get_cells u]\n",
    );
    let cells = std::fs::read_to_string(&good).unwrap();
    // Input `B` of `NAND2` alone is renamed, with what refers to it.
    let start = cells.find("cell ( NAND2 )").expect("NAND2");
    let end = start + 1 + cells[start + 1..].find("cell (").expect("a later cell");
    let renamed = cells[start..end]
        .replace("pin ( B )", "pin ( B2 )")
        .replace("related_pin : \"B\"", "related_pin : \"B2\"")
        .replace("A & B", "A & B2")
        .replace("A B", "A B2");
    assert!(renamed.contains("pin ( B2 )"));
    let bad = format!("{}{renamed}{}", &cells[..start], &cells[end..]);
    let bad = write(&dir, "renamed.lib", &bad);
    for threads in ["1", "8"] {
        let extra = ["--threads", threads];
        fails(
            two_corners(&good, &bad, &verilog, &sdc, &extra),
            &["corner \"b\"", "renamed.lib", "partial.sdc:1:", "u/B"],
        );
    }
}

#[test]
fn a_library_fault_found_while_reading_the_constraints_names_the_library() {
    let dir = scratch("corner_sdc_library_fault");
    for (data, sdc, from, to) in [
        (
            "generated_clocks",
            "generated_clocks/propagated.sdc",
            "related_pin : \"A\";",
            "related_pin : \"A_TYPO\";",
        ),
        (
            "driving_cell",
            "driving_cell/driving_cell.sdc",
            "cell ( NAND2X )",
            "cell ( NAND2X_GONE )",
        ),
    ] {
        let (good, verilog) = if data == "generated_clocks" {
            (fixtures::cells(), opensta("generated_clocks/divider.v"))
        } else {
            (
                opensta("driving_cell/driving_cell.lib"),
                opensta("driving_cell/driving_cell.v"),
            )
        };
        let cells = std::fs::read_to_string(&good).unwrap();
        // Only the inverter's arc, in the case of the clock graph.
        let start = match data {
            "generated_clocks" => cells.find("cell ( INV )").unwrap(),
            _ => 0,
        };
        assert!(cells[start..].contains(from), "{data}");
        let text = format!(
            "{}{}",
            &cells[..start],
            cells[start..].replacen(from, to, 1)
        );
        let bad = write(&dir, &format!("{data}.lib"), &text);
        let sdc = opensta(sdc);
        for (a, b, name) in [(&good, &bad, "b"), (&bad, &good, "a")] {
            fails(
                two_corners(a, b, &verilog, &sdc, &[]),
                &[
                    &format!("corner {name:?}"),
                    self::text(&bad),
                    self::text(&sdc),
                ],
            );
        }
    }
}

#[test]
fn corner_guidance_refuses_numbers_that_overflow_during_rounding() {
    use chronos::cli::merged_guidance::MergedGuidanceReport;

    let mut files = Files::of(fixture("inv_chain"));
    let cells = std::fs::read_to_string(&files.liberty).expect("the cells");
    let (header, body) = cells.split_once('{').expect("the library group");
    let large = write(
        &scratch("corner_huge_fanout"),
        "large.lib",
        &format!("{header}{{\n  default_fanout_load : 1e305;\n  default_max_fanout : 1;{body}"),
    );
    let a = format!("a={}", text(&files.liberty));
    let b = format!("b={}", text(&large));
    let args = [
        "guidance",
        "--verilog",
        text(&files.verilog),
        "--sdc",
        text(&files.sdc),
        "--corner",
        &a,
        "--corner",
        &b,
    ];
    let output = stdout_of(chronos(&args));
    let merged = MergedGuidanceReport::from_json(std::str::from_utf8(&output).unwrap()).unwrap();
    assert!(merged.violations.iter().any(|row| {
        row.corner == "b" && row.pin == "u1/ZN" && row.value == 1e305 && row.slack == -1e305
    }));

    fails(
        chronos(&[args.as_slice(), &["--corner-reports"]].concat()),
        &["corner \"b\"", "fanout_load", "not a finite number"],
    );
    files.liberty = large;
    fails(
        files.run("guidance", &[]),
        &["fanout_load", "not a finite number"],
    );
}

#[test]
fn guidance_defaults_match_the_committed_documents_byte_for_byte() {
    for fixture in fixtures::ALL {
        let golden = fixture.verilog().with_file_name("golden.guidance.json");
        let golden = std::fs::read(golden).expect("a committed guidance document");
        let ours = stdout_of(Files::of(fixture).run("guidance", &[]));
        assert!(ours == golden, "{}", fixture.name);
    }
}

#[test]
fn guidance_takes_the_wire_model_and_reconvergence_options_in_both_forms() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../chronos-harness/tests/data/opensta/clock_tree");
    let clock_tree = Files {
        liberty: fixtures::cells(),
        verilog: data.join("clock_tree.v"),
        sdc: data.join("clock_tree.sdc"),
        spef: None,
    };
    for (files, extra) in [
        (
            Files::of(fixture("rc_pipeline")),
            &["--wire-model", "two-moment"][..],
        ),
        (clock_tree, &["--no-clock-reconvergence"][..]),
    ] {
        let corner = format!("only={}", text(&files.liberty));
        let spef = files
            .spef
            .as_ref()
            .map(|path| format!("only={}", text(path)));
        let run_corner = |extra: &[&str]| {
            let mut args = vec![
                "guidance",
                "--corner",
                &corner,
                "--verilog",
                text(&files.verilog),
                "--sdc",
                text(&files.sdc),
                "--corner-reports",
            ];
            if let Some(spef) = &spef {
                args.extend(["--corner-spef", spef]);
            }
            args.extend(extra);
            json(&stdout_of(chronos(&args)))
        };
        let before = json(&stdout_of(files.run("guidance", &[])));
        let after = json(&stdout_of(files.run("guidance", extra)));
        let key = "worst_setup_slack_ps";
        assert_ne!(before["summary"][key], after["summary"][key], "{extra:?}");
        for (options, single) in [(&[][..], &before), (extra, &after)] {
            let merged = run_corner(options);
            assert_eq!(merged["summary"][key], single["summary"][key]);
            assert_eq!(merged["reports"][0]["report"], *single, "{options:?}");
        }
    }
}

/// A corner of [`check_merged_guidance`]: a name, a library and, optionally,
/// parasitics.
type GuidanceCorner<'a> = (&'a str, PathBuf, Option<PathBuf>);

/// Compares the merged guidance of `corners` with the standalone guidance and
/// report of each, and returns it. The corners come in the order of their
/// names, so that the first of equal values is the expected winner.
fn check_merged_guidance(corners: &[GuidanceCorner<'_>], verilog: &Path, sdc: &Path) -> Value {
    let mut args: Vec<String> = [
        "guidance",
        "--verilog",
        text(verilog),
        "--sdc",
        text(sdc),
        "--corner-reports",
    ]
    .map(str::to_owned)
    .into();
    let mut singles = Vec::new();
    let mut reports = Vec::new();
    for (name, liberty, spef) in corners {
        args.extend(["--corner".to_owned(), format!("{name}={}", text(liberty))]);
        if let Some(spef) = spef {
            args.extend(["--corner-spef".to_owned(), format!("{name}={}", text(spef))]);
        }
        let files = Files {
            liberty: liberty.clone(),
            verilog: verilog.to_owned(),
            sdc: sdc.to_owned(),
            spef: spef.clone(),
        };
        singles.push(json(&stdout_of(files.run("guidance", &[]))));
        reports.push(json(&stdout_of(files.run("report", &[]))));
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let merged = json(&stdout_of(chronos(&args)));

    // The least of the values stated, and the first corner that states it.
    let least = |values: Vec<Option<f64>>| -> Option<(f64, usize)> {
        values
            .into_iter()
            .enumerate()
            .filter_map(|(index, value)| Some((value?, index)))
            .reduce(|kept, next| if next.0 < kept.0 { next } else { kept })
    };
    let name = |winner: Option<(f64, usize)>| match winner {
        Some((_, index)) => Value::from(corners[index].0),
        None => Value::Null,
    };

    for (index, (corner, ..)) in corners.iter().enumerate() {
        assert_eq!(merged["reports"][index]["corner"], *corner);
        let own = GuidanceReport::from_json(&merged["reports"][index]["report"].to_string());
        let single = GuidanceReport::from_json(&singles[index].to_string());
        assert_eq!(own.unwrap(), single.unwrap(), "{corner}");
    }

    let nets = merged["nets"].as_array().expect("nets");
    for single in &singles {
        assert_eq!(single["nets"].as_array().unwrap().len(), nets.len());
    }
    for (index, net) in nets.iter().enumerate() {
        for (value, corner, context) in [
            ("worst_setup_slack_ps", "setup_corner", &[][..]),
            ("worst_hold_slack_ps", "hold_corner", &[]),
            (
                "cap_slack_ff",
                "cap_corner",
                &["total_load_ff", "max_cap_limit_ff", "cap_limit_source"],
            ),
            (
                "slew_slack_ps",
                "slew_corner",
                &[
                    "worst_sink_slew_ps",
                    "max_slew_limit_ps",
                    "slew_limit_source",
                ],
            ),
            (
                "fanout_slack",
                "fanout_corner",
                &["fanout_load", "max_fanout_limit", "fanout_limit_source"],
            ),
        ] {
            let at = format!("{} {value}", net["net_name"]);
            let winner = least(
                singles
                    .iter()
                    .map(|single| single["nets"][index][value].as_f64())
                    .collect(),
            );
            assert_eq!(net[value].as_f64(), winner.map(|w| w.0), "{at}");
            assert_eq!(net[corner], name(winner), "{at}");
            for field in context {
                let expected = winner.map_or(Value::Null, |(_, corner)| {
                    singles[corner]["nets"][index][field].clone()
                });
                assert_eq!(net[*field], expected, "{at} {field}");
            }
        }
        assert_eq!(net["net_name"], singles[0]["nets"][index]["net_name"]);
        let reference = merged["summary"]["reference_slack_ps"].as_f64();
        match net["worst_setup_slack_ps"].as_f64().zip(reference) {
            Some((slack, reference)) => {
                let expected = (1.0 - slack / reference).clamp(0.0, 1.0);
                let ours = net["criticality"].as_f64().expect("a criticality");
                assert!((ours - expected).abs() < 1e-4, "{net}");
            }
            None => assert!(net["criticality"].is_null(), "{net}"),
        }
    }

    let mut expected = Vec::new();
    for (single, (corner, ..)) in singles.iter().zip(corners) {
        for violation in single["violations"].as_array().expect("violations") {
            let mut violation = violation.clone();
            violation["corner"] = Value::from(*corner);
            expected.push(violation.to_string());
        }
    }
    let violations = merged["violations"].as_array().expect("violations");
    let mut ours: Vec<String> = violations.iter().map(Value::to_string).collect();
    assert_eq!(
        merged["summary"]["electrical_violation_count"],
        expected.len()
    );
    ours.sort();
    expected.sort();
    assert_eq!(ours, expected);

    for (analysis, worst, winner, total) in [
        (
            "max",
            "worst_setup_slack_ps",
            "worst_setup_corner",
            "total_negative_setup_slack_ps",
        ),
        (
            "min",
            "worst_hold_slack_ps",
            "worst_hold_corner",
            "total_negative_hold_slack_ps",
        ),
    ] {
        let mut endpoints = std::collections::BTreeMap::<String, f64>::new();
        let mut per_corner = Vec::new();
        for report in &reports {
            let mut least_of_corner: Option<f64> = None;
            for endpoint in report["endpoints"].as_array().expect("endpoints") {
                if endpoint["analysis"] != analysis {
                    continue;
                }
                let slack = endpoint["slack_ps"].as_f64().expect("a slack");
                let kept = endpoints
                    .entry(endpoint["pin"].to_string())
                    .or_insert(slack);
                *kept = kept.min(slack);
                least_of_corner = Some(least_of_corner.map_or(slack, |kept| kept.min(slack)));
            }
            per_corner.push(least_of_corner);
        }
        let expected = least(per_corner);
        assert_eq!(merged["summary"][worst].as_f64(), expected.map(|w| w.0));
        assert_eq!(merged["summary"][winner], name(expected));
        match merged["summary"][total].as_f64() {
            Some(ours) => {
                let sum: f64 = endpoints.values().filter(|&&slack| slack < 0.0).sum();
                assert!((ours - sum).abs() < 1e-3, "{total}: {ours} {sum}");
            }
            None => assert!(endpoints.is_empty(), "{total}"),
        }
    }
    merged
}

/// A library of an inverter and a buffer with constant delays, whose limits
/// and fanout weights the arguments give.
fn split_library(inv: f64, buf: f64, cap: f64, weight: f64, fanout: f64, slew: f64) -> String {
    let cell = |name: &str, output: &str, function: &str, sense: &str, delay: f64| {
        format!(
            r#"
  cell ({name}) {{
    pin (A) {{ direction : input; capacitance : 2.0; max_transition : {slew};
               fanout_load : {weight}; }}
    pin ({output}) {{
      direction : output; function : "{function}";
      max_capacitance : {cap}; max_fanout : {fanout};
      timing () {{
        related_pin : "A"; timing_sense : {sense};
        cell_rise (t) {{ values ( "{delay}, {delay}" ); }}
        cell_fall (t) {{ values ( "{delay}, {delay}" ); }}
        rise_transition (t) {{ values ( "30.0, 30.0" ); }}
        fall_transition (t) {{ values ( "30.0, 30.0" ); }}
      }}
    }}
  }}"#
        )
    };
    format!(
        r#"library (split) {{
  time_unit : "1ps"; capacitive_load_unit (1, ff); voltage_unit : "1V";
  current_unit : "1mA"; pulling_resistance_unit (1, kohm); leakage_power_unit : "1nW";
  lu_table_template (t) {{ variable_1 : input_net_transition; index_1 ( "5.0, 50.0" ); }}
  {}{}
}}
"#,
        cell("INV", "ZN", "A'", "negative_unate", inv),
        cell("BUF", "Z", "A", "positive_unate", buf),
    )
}

#[test]
fn merged_guidance_agrees_with_standalone_runs() {
    let corners: Vec<GuidanceCorner<'_>> = {
        let mut corners: Vec<_> = three_corners()
            .into_iter()
            .map(|(name, liberty, spef)| (name, liberty, Some(spef)))
            .collect();
        corners.sort_by_key(|corner| corner.0);
        corners
    };
    let rc = fixture("rc_pipeline");
    let merged = check_merged_guidance(&corners, &rc.verilog(), &rc.sdc());
    assert_eq!(merged["summary"]["worst_setup_corner"], "slow");

    // The inverter is slow in one corner and the buffer in the other, so the
    // worst slacks of the endpoints come from different corners.
    let dir = scratch("split_guidance");
    let slow_inv = write(
        &dir,
        "inv.lib",
        &split_library(60.0, 10.0, 8.0, 1.0, 4.0, 100.0),
    );
    let slow_buf = write(
        &dir,
        "buf.lib",
        &split_library(40.0, 35.0, 9.0, 2.0, 5.0, 25.0),
    );
    let verilog = write(
        &dir,
        "split.v",
        "module split (a, b, y, z, w);\n  input a, b;\n  output y, z, w;\n  wire n;\n  \
         INV u1 (.A(a), .ZN(y));\n  BUF u2 (.A(b), .Z(n));\n  BUF u3 (.A(n), .Z(z));\n  \
         BUF u4 (.A(n), .Z(w));\nendmodule\n",
    );
    let clock = "create_clock -name v -period 50\n\
                 set_input_transition 10 [get_ports a]\n\
                 set_input_transition 10 [get_ports b]\n\
                 set_input_delay 0 -clock v [get_ports a]\n\
                 set_input_delay 0 -clock v [get_ports b]\n\
                 set_load -pin_load 10 [get_ports y]\n";
    let outputs = ["y", "z", "w"].map(|port| {
        format!(
            "set_output_delay 5 -clock v [get_ports {port}]\n\
             set_output_delay -min 0 -clock v [get_ports {port}]\n"
        )
    });
    let sdc = write(&dir, "split.sdc", &(clock.to_owned() + &outputs.concat()));
    let corners = [
        ("buf", slow_buf.clone(), None),
        ("inv", slow_inv.clone(), None),
    ];
    let merged = check_merged_guidance(&corners, &verilog, &sdc);
    // -15 at y from one corner, -25 at z and at w from the other.
    assert_eq!(merged["summary"]["total_negative_setup_slack_ps"], -65.0);
    assert_eq!(merged["summary"]["total_negative_hold_slack_ps"], 0.0);
    let net = |name: &str| {
        let nets = merged["nets"].as_array().unwrap();
        nets.iter().find(|net| net["net_name"] == name).unwrap()
    };
    assert_eq!(net("y")["setup_corner"], "inv");
    assert_eq!(net("y")["hold_corner"], "buf");
    assert_eq!(net("z")["setup_corner"], "buf");
    assert_eq!(net("n")["fanout_corner"], "buf");
    assert_eq!(net("n")["fanout_load"], 4.0);
    assert!(net("a")["cap_corner"].is_null());
    let at_y = merged["violations"].as_array().unwrap().iter();
    let at_y = at_y.filter(|v| v["pin"] == "u1/ZN" && v["kind"] == "max_capacitance");
    assert_eq!(at_y.count(), 2);

    // Equal values throughout go to the first name.
    let ties = [
        ("alpha", slow_inv.clone(), None),
        ("beta", slow_inv.clone(), None),
    ];
    let merged = check_merged_guidance(&ties, &verilog, &sdc);
    assert_eq!(merged["summary"]["worst_setup_corner"], "alpha");
    for net in merged["nets"].as_array().unwrap() {
        for corner in ["setup_corner", "hold_corner", "cap_corner", "slew_corner"] {
            assert_ne!(net[corner], "beta", "{net}");
        }
    }

    // No output delay, so no endpoint is timed.
    let untimed = clock.replace("set_load -pin_load 10 [get_ports y]", "");
    let untimed = write(&dir, "untimed.sdc", &untimed);
    let merged = check_merged_guidance(&corners, &verilog, &untimed);
    for key in [
        "worst_setup_slack_ps",
        "worst_setup_corner",
        "total_negative_setup_slack_ps",
        "total_negative_hold_slack_ps",
    ] {
        assert!(merged["summary"][key].is_null(), "{key}");
    }

    // The detailed reports are left out unless asked for.
    let output = corner_run("guidance", &three_corners(), &[]);
    assert!(json(&stdout_of(output))["reports"].is_null());
}
