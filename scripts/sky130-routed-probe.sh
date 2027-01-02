#!/usr/bin/env bash
# The routed SKY130 HD probe: places and routes the probe block in a pinned
# OpenROAD image, extracts SPEF, and compares chronos under each wire model
# with OpenSTA on the routed netlist and that SPEF
# (chronos-harness/probes/sky130/ROUTED.md). Opt-in: needs docker.
#
#   scripts/sky130-routed-probe.sh            route, extract and compare
#
# Arguments go to the comparison, such as `--delay-calculator lumped_cap`, or
# `--arc <from>,<to>,<edge>` for another cell arc in arc.md than the one that
# drives the reset net.
#
# Exits non-zero when the comparison is incomplete. OpenROAD and OpenSTA run
# as programs of the image; nothing of them is linked or vendored.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

IMAGE="openroad/orfs@sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b"
TOOLS=/OpenROAD-flow-scripts/tools/install/OpenROAD/bin
PLATFORM=/OpenROAD-flow-scripts/flow/platforms/sky130hd
BLOCK="$ROOT/chronos-harness/probes/sky130"
OUT="${CHRONOS_PROBE_OUT:-$ROOT/target/sky130-routed}"
LIB="sky130_fd_sc_hd__tt_025C_1v80.lib"

command -v docker >/dev/null || { echo "INCOMPLETE: docker is needed" >&2; exit 1; }
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
rm -f "$OUT"/{routed.def,routed.v,routed.spef,drc.rpt,summary.md,arc.md}

# The image as a program: `in_image <tool> <args>`, with this repository and
# the output directory mounted where they are.
in_image() {
    local tool="$1"
    shift
    docker run --rm --user "$(id -u):$(id -g)" -e HOME=/tmp \
        -e PROBE_DIR="$BLOCK" -e OUT_DIR="$OUT" \
        -v "$ROOT:$ROOT:ro" -v "$OUT:$OUT" -w "$OUT" "$IMAGE" "$tool" "$@"
}

start=$SECONDS
openroad() {
    in_image "$TOOLS/openroad" -no_init -no_splash -exit "$BLOCK/$1" >"$OUT/$2" 2>&1
}
if ! openroad route.tcl pnr.log || ! openroad netlist.tcl netlist.log \
    || [[ ! -s "$OUT/routed.spef" || ! -s "$OUT/routed.v" ]]; then
    echo "INCOMPLETE: place-and-route or extraction failed, see $OUT/pnr.log and netlist.log" >&2
    exit 1
fi
echo "place, route and extract: $((SECONDS - start)) s"

# The Liberty file of the image, so that both engines read the bytes the
# block was mapped to (the hash of the pre-layout probe).
in_image cat "$PLATFORM/lib/$LIB" >"$OUT/$LIB"
echo "ec0e1067a35c8bf20b11e58d1e8ac53326067e4dac84a125cc1b917a3518d0d9  $OUT/$LIB" \
    | sha256sum -c --quiet

{
    echo "image: $IMAGE"
    echo "openroad: $(in_image "$TOOLS/openroad" -version)"
    echo "sta: $(in_image "$TOOLS/sta" -version)"
    echo "platform: $(docker image inspect "$IMAGE" --format '{{.Os}}/{{.Architecture}}')"
    echo "host: $(uname -srm), $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2 | sed 's/^ //'), $(nproc) cpus"
    echo "rustc: $(rustc --version), release profile"
    echo "commit: $(git rev-parse HEAD)$(git diff --quiet HEAD || echo ' (modified)')"
    echo "sha256 of the platform files:"
    in_image bash -c "cd $PLATFORM && sha256sum lef/sky130_fd_sc_hd.tlef lef/sky130_fd_sc_hd_merged.lef lib/$LIB rcx_patterns.rules setRC.tcl make_tracks.tcl tapcell.tcl pdn.tcl fastroute.tcl"
    echo "sha256 of the inputs:"
    (cd "$BLOCK" && sha256sum sky130_block_netlist.v sky130_block.sdc route.tcl netlist.tcl)
    echo "sha256 of the outputs:"
    (cd "$OUT" && sha256sum routed.v routed.spef)
    echo "sha256 of routed.spef without its *DATE line:"
    grep -v '^\*DATE' "$OUT/routed.spef" | sha256sum
} >"$OUT/provenance.txt"
cat "$OUT/provenance.txt"

# OpenSTA as a program the probe can start. CHRONOS_STA replaces it; an
# empty value runs without an oracle, which reports INCOMPLETE.
cat >"$OUT/sta" <<WRAPPER
#!/bin/sh
exec docker run --rm --user $(id -u):$(id -g) -v "$ROOT:$ROOT:ro" -v "$OUT:$OUT" -w "$OUT" $IMAGE $TOOLS/sta "\$@"
WRAPPER
chmod +x "$OUT/sta"
STA="${CHRONOS_STA-$OUT/sta}"

CARGO_TARGET_DIR="$ROOT/target" cargo build --release -q -p chronos-harness --example sky130_routed
"$ROOT/target/release/examples/sky130_routed" \
    --lib "$OUT/$LIB" \
    --netlist "$OUT/routed.v" \
    --sdc "$BLOCK/sky130_block.sdc" \
    --spef "$OUT/routed.spef" \
    --top chronos_sky130_block \
    --out "$OUT" \
    --arc _1876_/RESET_B,_1876_/Q,fall \
    ${STA:+--sta "$STA"} "$@"
