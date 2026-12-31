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
        assert_eq!(searches.pulse_widths.len(), 4);
        let trials: usize = searches
            .searches
            .iter()
            .map(|s| s.runs)
            .chain(searches.pulse_widths.iter().map(|p| p.runs))
            .sum();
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
            c["simulator_invocations"], searches.searches.len() + searches.pulse_widths.len(), endpoints.len());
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

/// PATH with the counting stand-in ahead of any installed ngspice.
#[cfg(unix)]
fn stand_in(dir: &Path) -> std::ffi::OsString {
    use std::os::unix::fs::PermissionsExt;

    let shim = dir.join("ngspice");
    fs::write(&shim, include_str!("data/counting-ngspice.py")).unwrap();
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
    std::env::join_paths(
        std::iter::once(dir.to_owned())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap()
}

/// The demo library's header and its inverter.
#[cfg(unix)]
fn inverter() -> String {
    let demo = include_str!("data/demo.lib");
    format!("{}}}\n", demo.split_once("  cell (NAND2)").unwrap().0)
}

#[cfg(unix)]
#[test]
fn a_cell_without_a_typed_model_is_refused_alone() {
    let (root, request) = fixture();
    let dir = root.path();
    let library = inverter();
    let library = library.trim_end().strip_suffix('}').unwrap();
    fs::write(
        dir.join("batch.lib"),
        format!("{library}  cell (NAND2) {{ pin (A, B) {{ direction : input; }} }}\n}}\n"),
    )
    .unwrap();
    let path = stand_in(dir);
    for (dest, strict, code) in [("out", false, 0), ("strict", true, 2)] {
        let mut cmd = command(dir, &request, dest);
        cmd.env("PATH", &path)
            .env("CHRONOS_CHAR_TEST_LOG", dir.join("log"));
        if strict {
            cmd.arg("--strict");
        }
        status(cmd.output().unwrap(), code);
        let report = summary(&dir.join(dest));
        for corner in report["corners"].as_array().unwrap() {
            assert_eq!(corner["cells"][0]["status"], "completed");
            let refused = &corner["cells"][1];
            assert_eq!(refused["name"], "NAND2");
            assert_eq!(refused["status"], "refused");
            assert_eq!(refused["simulator_invocations"], 0);
            let reason = refused["reason"].as_str().unwrap();
            assert!(
                reason.contains("pin group needs exactly one name"),
                "{reason}"
            );
            let lib = fs::read_to_string(dir.join(dest).join(corner["library"].as_str().unwrap()))
                .unwrap();
            assert!(
                lib.contains("cell (INV)") && !lib.contains("NAND2"),
                "{lib}"
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn an_existing_output_directory_is_filled_in_place() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    let (root, request) = fixture();
    let dir = root.path();
    fs::write(dir.join("batch.lib"), inverter()).unwrap();
    let path = stand_in(dir);
    let private = dir.join("private");
    let current = dir.join("current");
    for out in [&private, &current] {
        fs::create_dir(out).unwrap();
        fs::set_permissions(out, fs::Permissions::from_mode(0o700)).unwrap();
        let before = fs::metadata(out).unwrap().ino();
        let mut cmd = command(dir, &request, "unused");
        // The later --out-dir wins: "." from inside the empty directory.
        if out == &current {
            cmd.current_dir(out).args(["--out-dir", "."]);
        } else {
            cmd.args(["--out-dir"]).arg(out);
        }
        cmd.env("PATH", &path)
            .env("CHRONOS_CHAR_TEST_LOG", dir.join("log"));
        status(cmd.output().unwrap(), 0);
        let after = fs::metadata(out).unwrap();
        assert_eq!(
            (after.ino(), after.permissions().mode() & 0o777),
            (before, 0o700)
        );
        let mut files = fs::read_dir(out)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        files.sort();
        assert_eq!(files, ["nominal.lib", "summary.json", "warm.lib"]);
    }
}

#[cfg(unix)]
#[test]
fn nested_includes_follow_the_requested_symlink() {
    if !ngspice::installed("symlinked corner models") {
        return;
    }
    let (root, mut request) = fixture();
    let dir = root.path();
    fs::write(dir.join("batch.lib"), inverter()).unwrap();
    // One wrapper, linked into two corner directories. Its relative include
    // must read the parameters beside the link, not those beside the target.
    let models = include_str!("data/models.sp");
    for (folder, kp) in [("shared", "183u"), ("fast", "260u"), ("slow", "120u")] {
        let folder = dir.join(folder);
        fs::create_dir(&folder).unwrap();
        let params = models.replace("kp=183u", &format!("kp={kp}"));
        fs::write(folder.join("params.sp"), params).unwrap();
    }
    fs::write(dir.join("shared/model.sp"), ".include \"params.sp\"\n").unwrap();
    for (i, name) in ["fast", "slow"].into_iter().enumerate() {
        std::os::unix::fs::symlink("../shared/model.sp", dir.join(name).join("model.sp")).unwrap();
        request["corners"][i] = json!({
            "name": name, "voltage": 1.2, "temperature": 25,
            "model_files": [format!("{name}/model.sp")]
        });
    }
    status(command(dir, &request, "out").output().unwrap(), 0);

    let slews_ps = [8.0, 32.0];
    let loads_ff = [2.0, 8.0];
    let libraries = ["fast", "slow"].map(|name| {
        let sweep = Sweep {
            corner: Corner {
                voltage: 1.2,
                temperature: 25.0,
            },
            slews_ps: &slews_ps,
            loads_ff: &loads_ff,
            setup_hold: serde_json::from_value(request["setup_hold"].clone()).unwrap(),
        };
        let source = [format!("{name}/model.sp"), "cells.sp".into()]
            .map(|f| format!(".include \"{}\"", dir.join(f).display()))
            .join("\n");
        let (expected, _) =
            characterize_with_report(&inverter(), &sweep, &Ngspice::new(&source)).unwrap();
        let actual = fs::read_to_string(dir.join("out").join(format!("{name}.lib"))).unwrap();
        assert_eq!(actual, expected, "{name}");
        actual
    });
    assert_ne!(libraries[0], libraries[1]);
}
