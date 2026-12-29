#!/usr/bin/env bash
# The SKY130 HD probe: fetches the pinned open-PDK Liberty file (and the LEF
# files OpenROAD needs to link a design) into target/pdk/, checks every
# SHA-256 before anything reads it, and times the probe block with chronos
# and with OpenSTA as separate engines
# (chronos-harness/probes/sky130/README.md).
#
#   scripts/sky130-probe.sh            fetch, check, and run the probe
#   scripts/sky130-probe.sh synth      also map the block with Yosys first
#
# The PDK files stay outside git: target/ is ignored, and the files are
# fetched again when absent. The oracle is the executable OPENSTA_BIN names,
# else `sta` on PATH, else `openroad` on PATH. OpenROAD embeds OpenSTA but
# needs a technology and its cells to link a design, so when the executable
# is OpenROAD the LEF files are fetched and passed to it as well; with `sta`
# they are not read. Without any of the three the probe times chronos alone
# and says so. The probe runs in release mode, from the repository root.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

PDK_DIR="${CHRONOS_PDK_DIR:-$ROOT/target/pdk}"
OUT_DIR="${CHRONOS_PROBE_OUT:-$ROOT/target/sky130-probe}"
# ORFS, LIB, LIB_SHA256 and fetch, shared with sky130-char-probe.sh.
# shellcheck source=scripts/sky130-fetch.sh
source "$ROOT/scripts/sky130-fetch.sh"
TLEF="sky130_fd_sc_hd.tlef"
TLEF_SHA256="fc5585b2618123f0f660082307f1be920491d2d0d35c50e90459db09d145c1c1"
MLEF="sky130_fd_sc_hd_merged.lef"
MLEF_SHA256="31fb89ed453fc41c4a5f95c1cbdc59ae2605e7971d6c2f7796029554d0eb2c72"

fetch "$LIB" "$LIB_SHA256" "$ORFS/lib/$LIB"
fetch "$TLEF" "$TLEF_SHA256" "$ORFS/lef/$TLEF"
fetch "$MLEF" "$MLEF_SHA256" "$ORFS/lef/$MLEF"

if [[ "${1:-}" == "synth" ]]; then
    command -v yosys >/dev/null || { echo "yosys is needed for synth" >&2; exit 1; }
    mkdir -p "$OUT_DIR"
    echo "yosys $(yosys -V)"
    sed "s|target/pdk|$PDK_DIR|g" chronos-harness/probes/sky130/synth.ys >"$OUT_DIR/synth.ys"
    # Named relative to the root, so the log does not carry a host path.
    yosys -q -l "$OUT_DIR/synth.log" -s "${OUT_DIR#"$ROOT"/}/synth.ys"
fi

# The oracle: the executable OPENSTA_BIN names, else `sta` on the search
# path, else OpenROAD, which embeds OpenSTA. OpenROAD links a design only
# after a technology and its cells are read, so its run takes the LEF files.
ORACLE=()
if [[ -n "${OPENSTA_BIN:-}" ]]; then
    sta="$OPENSTA_BIN"
else
    sta="$(command -v sta || command -v openroad || true)"
fi
if [[ -n "$sta" ]]; then
    ORACLE=(--oracle "$sta")
    if [[ "$(basename "$sta")" == openroad* ]]; then
        ORACLE+=(--lef "$PDK_DIR/$TLEF" --lef "$PDK_DIR/$MLEF")
    fi
fi

CARGO_TARGET_DIR="$ROOT/target" cargo build --release -q -p chronos-harness --example sky130_probe
echo "host: $(uname -srmo), $(grep -m1 'model name' /proc/cpuinfo 2>/dev/null | cut -d: -f2 | sed 's/ //g'), $(nproc) cpus"
echo "rustc: $(rustc --version), cargo: $(cargo --version), profile: release"
"$ROOT/target/release/examples/sky130_probe" \
    --lib "$PDK_DIR/$LIB" \
    --netlist chronos-harness/probes/sky130/sky130_block_netlist.v \
    --sdc chronos-harness/probes/sky130/sky130_block.sdc \
    --top chronos_sky130_block \
    --out "$OUT_DIR" \
    "${ORACLE[@]}"
echo "results in $OUT_DIR (probe.json, oracle.tcl, oracle_report.txt, oracle_report.json)"
