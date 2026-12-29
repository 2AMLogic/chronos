//! The installed command's request, partial results, process counts and
//! worker bound, and its two-corner output against the one-corner Rust API.

#[path = "common/ngspice.rs"]
mod ngspice;

use chronos_char::{characterize_with_report, Corner, Limits, Ngspice, SetupHold, Sweep};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use tempfile::TempDir;

fn data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data")
}

fn fixture() -> (TempDir, Value) {
    let dir = tempfile::tempdir().unwrap();
    for file in ["batch.lib", "cells.sp", "flops.sp", "models.sp"] {
        fs::copy(data().join(file), dir.path().join(file)).unwrap();
    }
    (
        dir,
        serde_json::from_str(include_str!("data/two-corner.json")).unwrap(),
    )
}

fn command(dir: &Path, request: &Value, dest: &str) -> Command {
    let path = dir.join("request.json");
    fs::write(&path, serde_json::to_vec(request).unwrap()).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_chronos-char"));
    cmd.arg(path).arg("--out-dir").arg(dir.join(dest));
    cmd
}

fn summary(dir: &Path) -> Value {
    serde_json::from_slice(&fs::read(dir.join("summary.json")).unwrap()).unwrap()
}

#[track_caller]
fn status(output: Output, code: i32) -> String {
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(code), "{stderr}");
    stderr
}

#[test]
fn help_and_invalid_requests() {
    let help = Command::new(env!("CARGO_BIN_EXE_chronos-char"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8(help.stdout)
        .unwrap()
        .contains("trusted SPICE"));

    let (dir, valid) = fixture();
    for (key, replacement, diagnostic) in [
        ("/slews_ps", json!([0, 2]), "slews_ps"),
        ("/slews_ps", json!([8]), "slews_ps"),
        ("/loads_ff", json!([2, 1]), "loads_ff"),
        ("/loads_ff", json!([2, 2]), "loads_ff"),
        ("/loads_ff", json!([-1, 2]), "loads_ff"),
        ("/corners/1/name", json!("nominal"), "corners[1].name"),
        ("/corners/1/name", json!("../elsewhere"), "corners[1].name"),
        ("/corners/1/voltage", json!(-1), "voltage"),
        (
            "/corners/1/temperature",
            json!("warm"),
            "corners[1].temperature",
        ),
        (
            "/corners/1/model_files",
            json!(["absent.sp"]),
            "corners[1].model_files",
        ),
        ("/corners", json!([]), "corners"),
        (
            "/setup_hold/limits/bracket_ps",
            json!([-200, 32]),
            "bracket_ps",
        ),
        ("/setup_hold/limits/limit_ps", json!(-2), "limit_ps"),
        (
            "/setup_hold/limits/resolution_ps",
            json!(0),
            "resolution_ps",
        ),
        ("/setup_hold/settled_ps", json!(1), "settled_ps"),
        ("/setup_hold/degradation", json!(-0.1), "degradation"),
        ("/spice_files", json!([]), "spice_files"),
        ("/skeleton", json!("missing.lib"), "skeleton"),
    ] {
        let mut request = valid.clone();
        *request.pointer_mut(key).unwrap() = replacement;
        let err = status(
            command(dir.path(), &request, "out")
                .env("PATH", dir.path())
                .output()
                .unwrap(),
            1,
        );
        assert!(err.contains(diagnostic), "{key}: {err}");
        assert!(!dir.path().join("out").exists());
    }
    let mut unknown = valid.clone();
    unknown["corners"][1]["temp"] = json!(50);
    let err = status(command(dir.path(), &unknown, "out").output().unwrap(), 1);
    assert!(err.contains("unknown field `temp`"), "{err}");
    for jobs in ["0", "-1", "auto"] {
        let err = status(
            command(dir.path(), &valid, "out")
                .args(["--jobs", jobs])
                .output()
                .unwrap(),
            1,
        );
        assert!(err.contains("--jobs"), "{err}");
    }
    let err = status(
        command(dir.path(), &valid, "out")
            .env("PATH", dir.path())
            .output()
            .unwrap(),
        1,
    );
    assert!(err.contains("ngspice"), "{err}");
    assert!(!dir.path().join("out").exists());
}

#[cfg(unix)]
#[test]
fn refusals_counts_and_order_across_workers() {
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt;

    let (root, mut request) = fixture();
    let dir = root.path();
    // Three independent cells keep work pending with two workers.
    let demo = include_str!("data/demo.lib");
    let (header, cells) = demo.split_once("  cell (INV)").unwrap();
    let (inv, _) = cells.split_once("  cell (NAND2)").unwrap();
    fs::write(
        dir.join("batch.lib"),
        format!("{header}  cell (INV){inv}  cell (BAD){inv}  cell (LAST){inv}}}"),
    )
    .unwrap();
    // A corner can also use the common files alone.
    request["corners"][0]
        .as_object_mut()
        .unwrap()
        .remove("model_files");
    let shim = dir.join("ngspice");
    fs::write(&shim, include_str!("data/counting-ngspice.py")).unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(dir.to_owned())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();

    for (folder, workers) in [("serial", 1), ("parallel", 2)] {
        let log = dir.join(format!("{folder}.log"));
        let mut cmd = command(dir, &request, folder);
        cmd.env("PATH", &path).env("CHRONOS_CHAR_TEST_LOG", &log);
        if workers == 2 {
            cmd.args(["--jobs", "2", "--strict"])
                .env("CHRONOS_CHAR_TEST_RENDEZVOUS", "1");
        }
        status(cmd.output().unwrap(), if workers == 1 { 0 } else { 2 });
        let mut live = 0;
        let mut peak = 0;
        let mut counts = BTreeMap::new();
        let events = fs::read_to_string(log).unwrap();
        for line in events.lines() {
            let fields = line.split_whitespace().collect::<Vec<_>>();
            match fields[..] {
                ["start", temp, cell] => {
                    *counts.entry((temp, cell)).or_insert(0) += 1;
                    live += 1;
                    peak = peak.max(live);
                }
                ["end", _, _] => live -= 1,
                _ => panic!("unexpected event: {line}"),
            }
        }
        assert_eq!((live, peak), (0, workers));
        let out = dir.join(folder);
        let report = summary(&out);
        for (i, (corner, temp)) in [("nominal", "25"), ("warm", "50")].into_iter().enumerate() {
            let c = &report["corners"][i];
            assert_eq!(c["name"], corner);
            let library = fs::read_to_string(out.join(c["library"].as_str().unwrap())).unwrap();
            let lib =
                chronos::liberty::Library::from_ast(&chronos::liberty::parse(&library).unwrap())
                    .unwrap();
            assert_eq!(
                lib.cells
                    .iter()
                    .map(|c| c.name.as_str())
                    .collect::<Vec<_>>(),
                ["INV", "LAST"]
            );
            let mut total = 0;
            for (j, name) in ["INV", "BAD", "LAST"].into_iter().enumerate() {
                let cell = &c["cells"][j];
                assert_eq!(cell["name"], name);
                let observed = counts[&(temp, name)];
                assert!(observed > 0);
                assert_eq!(cell["simulator_invocations"], observed);
                total += observed;
                if name == "BAD" {
                    assert_eq!(cell["status"], "refused");
                    assert!(cell["reason"]
                        .as_str()
                        .unwrap()
                        .contains("no operating point for BAD"));
                } else {
                    assert_eq!(cell["status"], "completed");
                }
            }
            assert_eq!(c["simulator_invocations"], total);
        }
    }
    for file in ["nominal.lib", "warm.lib", "summary.json"] {
        assert_eq!(
            fs::read(dir.join("parallel").join(file)).unwrap(),
            fs::read(dir.join("serial").join(file)).unwrap(),
            "{file}"
        );
    }
}

#[test]
fn two_corners_match_direct_characterization_and_time_a_design() {
    if !ngspice::installed("two-corner command") {
        return;
    }
    let (root, mut request) = fixture();
    let dir = root.path();
    // Change the warm model as well as its voltage and temperature so
    // reusing the first corner's process definitions is observable.
    fs::write(
        dir.join("warm.sp"),
        include_str!("data/models.sp").replace("kp=183u", "kp=180u"),
    )
    .unwrap();
    request["corners"][1]["model_files"] = json!(["warm.sp"]);
    let out = dir.join("out");
    fs::create_dir(&out).unwrap();
    status(
        command(dir, &request, "out")
            .args(["--jobs", "2", "--strict"])
            .output()
            .unwrap(),
        0,
    );

    let verilog = dir.join("capture.v");
    let sdc = dir.join("capture.sdc");
    fs::write(
        &verilog,
        "module capture(clk,d,q);
        input clk, d; output q; wire n;
        INV inv (.A(d), .Y(n)); DFF cap (.CK(clk), .D(n), .Q(q)); endmodule",
    )
    .unwrap();
    fs::write(
        &sdc,
        "create_clock -name clk -period 400 [get_ports clk]
        set_input_transition 8 [get_ports clk]
        set_clock_transition 8 [get_clocks clk]
        set_input_transition 8 [get_ports d]
        set_input_delay 16 -clock clk [get_ports d]
        set_load 4 [get_ports q]
        set_output_delay 0 -clock clk [get_ports q]",
    )
    .unwrap();

    let report = summary(&out);
    for (i, (name, voltage, temperature, model)) in [
        ("nominal", 1.2, 25.0, "models.sp"),
        ("warm", 1.15, 50.0, "warm.sp"),
    ]
    .into_iter()
    .enumerate()
    {
        let sweep = Sweep {
            corner: Corner {
                voltage,
                temperature,
            },
            slews_ps: &[8.0, 32.0],
            loads_ff: &[2.0, 8.0],
            setup_hold: SetupHold {
                limits: Limits {
                    bracket_ps: [-16.0, 32.0],
                    limit_ps: 120.0,
                    resolution_ps: 4.0,
                },
                settled_ps: 250.0,
                degradation: 0.08,
            },
        };
        let source = [model, "cells.sp", "flops.sp"]
            .map(|f| format!(".include \"{}\"", dir.join(f).display()))
            .join("\n");
        let (expected, searches) = characterize_with_report(
            include_str!("data/batch.lib"),
            &sweep,
            &Ngspice::new(&source),
        )
        .unwrap();
        let c = &report["corners"][i];
        assert_eq!(c["name"], name);
        assert_eq!(c["cells"][0]["status"], "completed");
        assert_eq!(c["cells"][1]["status"], "completed");
        assert_eq!(searches.searches.len(), 16);
        let trials: usize = searches.searches.iter().map(|s| s.runs).sum();
        assert!(c["cells"][1]["simulator_invocations"].as_u64().unwrap() > trials as u64);
        let lib = out.join(format!("{name}.lib"));
        assert_eq!(fs::read_to_string(&lib).unwrap(), expected, "{name}");
        let timed = Command::new(env!("CARGO"))
            .args([
                "run",
                "--quiet",
                "-p",
                "chronos",
                "--bin",
                "chronos",
                "--",
                "report",
                "--liberty",
            ])
            .arg(&lib)
            .arg("--verilog")
            .arg(&verilog)
            .arg("--sdc")
            .arg(&sdc)
            .output()
            .unwrap();
        assert!(
            timed.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&timed.stderr)
        );
        let timing: Value = serde_json::from_slice(&timed.stdout).unwrap();
        let endpoints = timing["endpoints"].as_array().unwrap();
        eprintln!("{name} ({voltage} V, {temperature} °C): {} processes, {} constraint points match the direct run, {} timed endpoints",
            c["simulator_invocations"], searches.searches.len(), endpoints.len());
        for pin in ["cap/D", "q"] {
            for analysis in ["min", "max"] {
                assert!(
                    endpoints
                        .iter()
                        .any(|e| e["pin"] == pin && e["analysis"] == analysis),
                    "{name}: {endpoints:?}"
                );
            }
        }
    }
}
