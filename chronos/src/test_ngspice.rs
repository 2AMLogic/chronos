//! Finding ngspice for the live comparisons of the unit tests.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// The first `ngspice` of `search_path` that runs, with what `--version`
/// printed. Relative entries are taken from `caller`, so the path returned
/// still runs from a scratch directory.
pub(crate) fn ngspice_on_path(caller: &Path, search_path: &OsStr) -> Option<(PathBuf, Output)> {
    use std::io::ErrorKind::{NotFound, PermissionDenied};

    let name = format!("ngspice{}", std::env::consts::EXE_SUFFIX);
    for dir in std::env::split_paths(search_path) {
        let path = caller.join(dir).join(&name);
        if !path.is_file() {
            continue;
        }
        match Command::new(&path).arg("--version").output() {
            Ok(version) => return Some((path, version)),
            Err(err) if matches!(err.kind(), PermissionDenied | NotFound) => continue,
            Err(err) => panic!("could not run {}: {err}", path.display()),
        }
    }
    None
}

/// Set by CI, which builds the pinned ngspice and puts it on the path, so
/// that a test reaching for a missing simulator fails instead of skipping.
const REQUIRE_NGSPICE: &str = "CHRONOS_REQUIRE_NGSPICE";

/// The outcome of a live comparison that found no ngspice: a failure under
/// `CHRONOS_REQUIRE_NGSPICE`, as in CI, and otherwise a skip that says `why`
/// it was not simulated.
pub(crate) fn no_ngspice(why: &str) {
    if std::env::var_os(REQUIRE_NGSPICE).is_some_and(|value| !value.is_empty()) {
        panic!(
            "{REQUIRE_NGSPICE} is set, so this test cannot skip: ngspice is not on PATH, so {why}"
        );
    }
    println!("skipping: ngspice is not on PATH, so {why}");
}
