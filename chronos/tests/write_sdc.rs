#![cfg(feature = "cli")]

//! `chronos report` on what `write_sdc` wrote for a design, against the same
//! run on the committed constraints (`fixtures/write_sdc/`). The reports are
//! compared byte for byte.

use std::path::{Path, PathBuf};
use std::process::Command;

use chronos_harness::fixtures;

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

/// The JSON `chronos report` prints for these inputs.
fn report(liberty: &Path, verilog: &Path, top: &str, sdc: &Path, spef: Option<&Path>) -> Vec<u8> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_chronos"));
    command
        .arg("report")
        .arg("--liberty")
        .arg(liberty)
        .arg("--verilog")
        .arg(verilog)
        .args(["--top", top])
        .arg("--sdc")
        .arg(sdc);
    if let Some(spef) = spef {
        command.arg("--spef").arg(spef);
    }
    let output = command.output().expect("chronos runs");
    assert!(output.status.success(), "{sdc:?}: {output:?}");
    output.stdout
}

fn exported(name: &str) -> PathBuf {
    repository().join(format!("fixtures/write_sdc/{name}.sdc"))
}

#[test]
fn exported_fixture_constraints_give_the_same_report() {
    for fixture in fixtures::ALL {
        let spef = fixture.spef();
        let run = |sdc: &Path| {
            report(
                &fixtures::cells(),
                &fixture.verilog(),
                fixture.top(),
                sdc,
                spef.as_deref(),
            )
        };
        assert_eq!(
            run(&exported(fixture.name)),
            run(&fixture.sdc()),
            "{}",
            fixture.name
        );
    }
}

#[test]
fn exported_shifted_clock_gives_the_same_report() {
    let design = repository().join("chronos-harness/tests/data/opensta/generated_clocks");
    let run = |sdc: &Path| {
        report(
            &fixtures::cells(),
            &design.join("divider.v"),
            "divider",
            sdc,
            None,
        )
    };
    assert_eq!(
        run(&exported("divider_edges_shifted")),
        run(&design.join("edges_shifted.sdc"))
    );
}

/// The SKY130 Liberty file is outside git, so this runs only where
/// `scripts/sky130-probe.sh` has fetched it.
#[test]
fn exported_sky130_constraints_give_the_same_report() {
    let pdk = std::env::var_os("CHRONOS_PDK_DIR")
        .map_or_else(|| repository().join("target/pdk"), PathBuf::from);
    let liberty = pdk.join("sky130_fd_sc_hd__tt_025C_1v80.lib");
    if !liberty.exists() {
        eprintln!("skipping: {} is not fetched", liberty.display());
        return;
    }
    let probes = repository().join("chronos-harness/probes/sky130");
    let run = |sdc: &Path| {
        report(
            &liberty,
            &probes.join("sky130_block_netlist.v"),
            "chronos_sky130_block",
            sdc,
            None,
        )
    };
    let original = probes.join("sky130_block.sdc");
    assert_eq!(run(&exported("sky130_block")), run(&original));
}
