#!/usr/bin/env bash
# The SKY130 HD characterization probe: fetches three transistor-level cells,
# the typical-corner models of the two devices they use and the pinned
# published Liberty, checks every SHA-256 before anything reads them,
# characterizes the cells with chronos-char and ngspice at 1.8 V and 25 C,
# and writes the differences from the published values
# (chronos-char/probes/sky130/README.md).
#
#   scripts/sky130-char-probe.sh
#
# Inputs are cached in target/pdk/ and results written to
# target/sky130-char-probe/, both outside git. It needs curl and ngspice.
# It is opt-in: nothing in CI runs it. The cells run one after another.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

PDK_DIR="${CHRONOS_PDK_DIR:-$ROOT/target/pdk}"
OUT_DIR="${CHRONOS_CHAR_PROBE_OUT:-$ROOT/target/sky130-char-probe}"
# ORFS, LIB, LIB_SHA256 and fetch, shared with sky130-probe.sh.
# shellcheck source=scripts/sky130-fetch.sh
source "$ROOT/scripts/sky130-fetch.sh"

# The upstream revisions of the cell netlists and the device models.
CELLS_REV="ac7fb61f06e6470b94e8afdf7c25268f62fbd7b1"
PR_REV="f62031a1be9aefe902d6d54cddd6f59b57627436"
CELLS="https://raw.githubusercontent.com/google/skywater-pdk-libs-sky130_fd_sc_hd/$CELLS_REV/cells"
MODELS="https://raw.githubusercontent.com/google/skywater-pdk-libs-sky130_fd_pr/$PR_REV/cells"

command -v ngspice >/dev/null || { echo "ngspice is needed" >&2; exit 1; }
# One ngspice thread. These decks are a few dozen transistors, and on a busy
# host the spinning of ngspice's OpenMP workers can slow a run a hundredfold.
export OMP_THREAD_LIMIT=1

fetch "$LIB" "$LIB_SHA256" "$ORFS/lib/$LIB"

cell() { # <directory> <cell> <sha256>
    fetch "$2.spice" "$3" "$CELLS/$1/$2.spice"
}
cell inv sky130_fd_sc_hd__inv_1 1099e3641c46d241852db47974540b3ad161e20e01b74f2fd5cc152627011909
cell nand2 sky130_fd_sc_hd__nand2_1 1e2261e7a2f4e20b2ecbde8d1f16fe2071281487a83aa03846bb9f68b61ad30d
cell dfxtp sky130_fd_sc_hd__dfxtp_1 39049c3c6a74ac24fdc0d93528dd5b0e15f7ef51729008913bdeeee0d8ead2df

model() { # <device> <file suffix> <sha256>
    local file="sky130_fd_pr__$1__$2.spice"
    fetch "$file" "$3" "$MODELS/$1/$file"
}
model nfet_01v8 mismatch.corner 24a3b29d7d7f26f99098811c31eb5497950a3aed520ab83768a96f35467fe818
model nfet_01v8 tt.corner 0c03b2e5727c414942f1d2b27e19a68724fb84be90b2c73b361ad41779311130
model nfet_01v8 tt.pm3 3d706d50cf2e57175aea78bcf27e4ee07d9f750b154a4b06e6090531364a831b
model pfet_01v8_hvt mismatch.corner 05e258ab6724c8276cc058f6dba732e8024c5f0bb79ff3131ca219143491d631
model pfet_01v8_hvt tt.corner 69401f9b657f9ebb20d201d39e3fbf36b68628307d6fa982168fa51db3e77b03
model pfet_01v8_hvt tt.pm3 f575eef5caea7f9638fa7e1b0078aedcf6d8513f5499b5bb79399186557881f2

CARGO_TARGET_DIR="$ROOT/target" cargo build --release -q -p chronos-char --example sky130_compare
mkdir -p "$OUT_DIR"

{
    echo "command: scripts/sky130-char-probe.sh"
    echo "chronos: $(git rev-parse HEAD)$(git diff --quiet HEAD || echo ' (modified)')"
    echo "cells: google/skywater-pdk-libs-sky130_fd_sc_hd@$CELLS_REV"
    echo "models: google/skywater-pdk-libs-sky130_fd_pr@$PR_REV"
    echo "liberty: $LIB sha256 $LIB_SHA256"
    echo "ngspice: $(ngspice --version | grep -m1 -o 'ngspice-[0-9.]*')"
    echo "rustc: $(rustc --version), cargo: $(cargo --version), profile: release"
    echo "host: $(uname -srmo), $(grep -m1 'model name' /proc/cpuinfo 2>/dev/null | cut -d: -f2 | sed 's/^ *//'), $(nproc --all) cpus"
    echo "OMP_THREAD_LIMIT: $OMP_THREAD_LIMIT"
    echo "load average at start: $(cut -d' ' -f1-3 /proc/loadavg 2>/dev/null)"
} | tee "$OUT_DIR/run.log"

SECONDS=0
"$ROOT/target/release/examples/sky130_compare" "$PDK_DIR" "$PDK_DIR/$LIB" "$OUT_DIR" 2>&1 |
    tee -a "$OUT_DIR/run.log"
{
    echo "wall time of characterization and comparison: ${SECONDS} s"
    echo "load average at end: $(cut -d' ' -f1-3 /proc/loadavg 2>/dev/null)"
} | tee -a "$OUT_DIR/run.log"
echo "results in $OUT_DIR (run.log, report.md, one .lib per cell)"
