//! Paths into the fixture corpus under `fixtures/`.
//!
//! Every fixture is one directory named after its top module, holding
//! `<name>.v` (gate-level Verilog), `<name>.sdc` (constraints),
//! `golden.json` (hand-derived expected timing report), `golden.sdf` (the
//! SDF file of the same analysis) and a `README.md` with the derivation. A
//! fixture with extracted parasitics also holds `<name>.spef`. All fixtures
//! share the cell library `fixtures/chronos_test_stdcells.lib`.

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
    /// Whether the fixture has extracted parasitics, in `<name>.spef`.
    pub parasitics: bool,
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

    /// Path of `<name>.spef`, for a fixture with extracted parasitics.
    pub fn spef(&self) -> Option<PathBuf> {
        self.parasitics
            .then(|| self.dir().join(format!("{}.spef", self.name)))
    }

    /// Path of `golden.json`.
    pub fn golden(&self) -> PathBuf {
        self.dir().join("golden.json")
    }

    /// Path of `golden.sdf`, the SDF file `chronos::sdf` writes for the
    /// fixture's analysis.
    pub fn golden_sdf(&self) -> PathBuf {
        self.dir().join("golden.sdf")
    }
}

/// Every fixture, in a fixed order.
pub const ALL: &[Fixture] = &[
    Fixture {
        name: "inv_chain",
        parasitics: false,
    },
    Fixture {
        name: "comb_mux_adder",
        parasitics: false,
    },
    Fixture {
        name: "reg_to_reg",
        parasitics: false,
    },
    Fixture {
        name: "async_reset",
        parasitics: false,
    },
    RC_PIPELINE,
];

/// The fixture with extracted parasitics: a two-flop pipeline whose clock
/// and data nets carry RC trees.
pub const RC_PIPELINE: Fixture = Fixture {
    name: "rc_pipeline",
    parasitics: true,
};

/// The fixtures of [`ALL`] without parasitics, in which every net is one
/// lumped capacitance. The oracle times these exactly as `chronos::sta`
/// does, and their `golden.json` is the oracle's own report. For a fixture
/// with parasitics the two use different wire models, so its golden report
/// is the hand derivation and its comparison with the oracle states the
/// differences (`tests/spef_sta.rs`).
pub fn lumped() -> impl Iterator<Item = &'static Fixture> {
    ALL.iter().filter(|fixture| !fixture.parasitics)
}
