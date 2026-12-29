//! The `chronos` binary as a user runs it: `report`, `guidance` and `sdf`
//! against the harness examples on the committed fixtures, its options, its
//! exit status and its diagnostics.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use chronos_cli::report::{Analysis, TimingReport};
use chronos_harness::fixtures::{self, Fixture};
use serde_json::Value;

const COMMANDS: [&str; 3] = ["report", "guidance", "sdf"];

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
fn wire_models_match_the_harness_example() {
    let files = Files::of(fixture("rc_pipeline"));
    let elmore = json(&stdout_of(files.run("report", &[])));
    for model in [
        "elmore",
        "two-moment",
        "two-moment-ramp",
        "effective-capacitance",
        "effective-capacitance-ramp",
        "effective-capacitance-ramp-wire",
    ] {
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
fn bad_options_and_a_failed_write_are_errors() {
    let files = Files::of(fixture("inv_chain"));
    for command in COMMANDS {
        fails(files.run(command, &["--bogus"]), &["--bogus", "usage:"]);
        fails(files.run(command, &["--out"]), &["--out needs a file"]);
        fails(chronos(&[command]), &["--liberty, --verilog and --sdc"]);
        let out = scratch("write").join("absent/out");
        fails(files.run(command, &["--out", text(&out)]), &[text(&out)]);
    }
    fails(
        files.run("report", &["--wire-model", "spice"]),
        &["unknown wire model \"spice\""],
    );
    for command in ["guidance", "sdf"] {
        let output = files.run(command, &["--no-clock-reconvergence"]);
        fails(output, &["unknown argument"]);
    }
}
