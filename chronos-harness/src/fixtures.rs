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
    /// Whether the library states a `clear` or `preset` arc on a cell of
    /// the fixture, which `chronos::sta` times and the oracle searches only
    /// when told to ([`crate::opensta::StaRun::preset_clear_arcs`]).
    pub preset_clear_arcs: bool,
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
        preset_clear_arcs: false,
    },
    Fixture {
        name: "comb_mux_adder",
        parasitics: false,
        preset_clear_arcs: false,
    },
    Fixture {
        name: "reg_to_reg",
        parasitics: false,
        preset_clear_arcs: false,
    },
    Fixture {
        name: "async_reset",
        parasitics: false,
        preset_clear_arcs: true,
    },
    FALSE_RECONVERGE,
    RC_PIPELINE,
];

/// The fixture of the timing exceptions: a register path and an input path
/// that reconverge on one pin, where a false path hides the register path.
/// Its `exceptions/` directory holds one constraint file per exception case,
/// each compared with the oracle by `tests/exceptions_sta.rs`.
pub const FALSE_RECONVERGE: Fixture = Fixture {
    name: "false_reconverge",
    parasitics: false,
    preset_clear_arcs: false,
};

/// The fixture with extracted parasitics: a two-flop pipeline whose clock
/// and data nets carry RC trees.
pub const RC_PIPELINE: Fixture = Fixture {
    name: "rc_pipeline",
    parasitics: true,
    preset_clear_arcs: false,
};

/// The fixture of [`ALL`] called `name`.
pub fn by_name(name: &str) -> Option<&'static Fixture> {
    ALL.iter().find(|fixture| fixture.name == name)
}

/// The error for a name [`by_name`] does not find: it lists the names of
/// [`ALL`].
pub fn unknown_fixture() -> String {
    let names: Vec<&str> = ALL.iter().map(|fixture| fixture.name).collect();
    format!("unknown fixture; choose from: {}", names.join(", "))
}

/// The fixture an SDC file belongs to: the directory `path` is in, or is
/// under when it is one of a fixture's subdirectories, that holds the Verilog
/// module of its own name. `None` when no directory up from `path` does.
pub fn of_sdc(path: impl AsRef<Path>) -> Option<&'static Fixture> {
    let mut dir = path.as_ref().parent();
    while let Some(at) = dir {
        if let Some(name) = at.file_name().and_then(|name| name.to_str()) {
            if let Some(fixture) = by_name(name) {
                return Some(fixture);
            }
        }
        dir = at.parent();
    }
    None
}

/// The fixtures of [`ALL`] without parasitics, in which every net is one
/// lumped capacitance. The oracle times these exactly as `chronos::sta`
/// does, and their `golden.json` is the oracle's own report. For a fixture
/// with parasitics the two use different wire models, so its golden report
/// is the hand derivation and its comparison with the oracle states the
/// differences (`tests/spef_sta.rs`).
pub fn lumped() -> impl Iterator<Item = &'static Fixture> {
    ALL.iter().filter(|fixture| !fixture.parasitics)
}
