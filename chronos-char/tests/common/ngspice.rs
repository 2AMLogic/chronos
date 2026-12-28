//! The external ngspice of the live characterizer tests: the availability
//! probe, shared by the combinational, latch and flip-flop targets, and the
//! runner that feeds a hand-written deck to the simulator on standard
//! input. Each test keeps its own decks and reads its own log.

// Each test binary compiles this module on its own and uses part of it.
#![allow(dead_code)]

use std::io::Write as _;
use std::process::{Command, Stdio};

/// Set by CI, which builds the pinned ngspice and puts it on the path, so
/// that a test reaching for a missing simulator fails instead of skipping.
const REQUIRE_NGSPICE: &str = "CHRONOS_REQUIRE_NGSPICE";

/// Whether ngspice is on `PATH`, printing its version line when it is. A
/// missing simulator skips the live tests of `suite`, which the skip
/// message names, unless `CHRONOS_REQUIRE_NGSPICE` is set to a nonempty
/// value, when the test fails instead.
pub fn installed(suite: &str) -> bool {
    match Command::new("ngspice").arg("-v").output() {
        Ok(result) => {
            assert!(result.status.success());
            eprintln!(
                "{}",
                String::from_utf8_lossy(&result.stdout)
                    .lines()
                    .find(|s| s.contains("ngspice-"))
                    .unwrap_or("ngspice")
            );
            true
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if std::env::var_os(REQUIRE_NGSPICE).is_some_and(|value| !value.is_empty()) {
                panic!("{REQUIRE_NGSPICE} is set, so this test cannot skip: ngspice is absent from PATH");
            }
            eprintln!("skipping live {suite} test: ngspice absent from PATH");
            false
        }
        Err(e) => panic!("ngspice -v: {e}"),
    }
}

/// Run a hand-written `deck` on external ngspice, fed on standard input from
/// the test-data directory, and return its log. A nonzero exit fails the
/// test with the deck and the stderr.
pub fn run(deck: &str) -> String {
    let mut child = Command::new("ngspice")
        .args(["-n", "-b"])
        .current_dir("tests/data")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(deck.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{deck}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}
