//! Paths into the fixture corpus under `fixtures/`.
//!
//! Every fixture is one directory named after its top module, holding
//! `<name>.v` (gate-level Verilog), `<name>.sdc` (constraints),
//! `golden.json` (hand-derived expected timing report) and a `README.md` with
//! the derivation. All fixtures share the cell library
//! `fixtures/chronos_test_stdcells.lib`.

use std::path::{Path, PathBuf};

/// The directory of the fixture corpus: `<repository>/fixtures`.
pub fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("chronos-harness lives inside the workspace")
        .join("fixtures")
}

/// File name of the shared synthetic cell library.
pub const CELLS: &str = "chronos_test_stdcells.lib";

/// Path of the shared synthetic cell library.
pub fn cells() -> PathBuf {
    root().join(CELLS)
}

/// One fixture circuit. `name` is the directory name and the Verilog module name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Fixture {
    pub name: &'static str,
}

impl Fixture {
    /// Directory of the fixture: `fixtures/<name>/`.
    pub fn dir(&self) -> PathBuf {
        root().join(self.name)
    }

    /// Name of the top-level Verilog module.
    pub fn top(&self) -> &'static str {
        self.name
    }

    /// Path of `<name>.v`.
    pub fn verilog(&self) -> PathBuf {
        self.dir().join(format!("{}.v", self.name))
    }

    /// Path of `<name>.sdc`.
    pub fn sdc(&self) -> PathBuf {
        self.dir().join(format!("{}.sdc", self.name))
    }

    /// Path of `golden.json`.
    pub fn golden(&self) -> PathBuf {
        self.dir().join("golden.json")
    }
}

/// Every fixture, in a fixed order.
pub const ALL: &[Fixture] = &[
    Fixture { name: "inv_chain" },
    Fixture {
        name: "comb_mux_adder",
    },
    Fixture { name: "reg_to_reg" },
];
