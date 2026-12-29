#!/usr/bin/env bash
# Captures what `write_sdc` writes for the repository's own designs and
# constraints, into fixtures/write_sdc/ (or the directory given). OpenROAD is
# run as an external program: it links each design, reads the committed SDC
# and writes it back. The files are committed unedited.
#
#   scripts/write-sdc-capture.sh [out-dir]
#
# `openroad` on PATH, else the executable OPENROAD_BIN names. The SKY130
# Liberty and LEF files are fetched and checked as sky130-probe.sh does.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$(mkdir -p "${1:-$ROOT/fixtures/write_sdc}" && cd "${1:-$ROOT/fixtures/write_sdc}" && pwd)"
cd "$ROOT"
openroad="${OPENROAD_BIN:-openroad}"
work="$(mktemp -d)"

PDK_DIR="${CHRONOS_PDK_DIR:-$ROOT/target/pdk}"
# ORFS, LIB, LIB_SHA256 and fetch.
# shellcheck source=scripts/sky130-fetch.sh
source "$ROOT/scripts/sky130-fetch.sh"
trap 'rm -rf "$work"; [[ -z "$part" ]] || rm -f "$part"' EXIT
pin_of() { sed -n "s/^$1=\"\(.*\)\"\$/\1/p" "$ROOT/scripts/sky130-probe.sh"; }
TLEF="$(pin_of TLEF)"
MLEF="$(pin_of MLEF)"
fetch "$LIB" "$LIB_SHA256" "$ORFS/lib/$LIB"
fetch "$TLEF" "$(pin_of TLEF_SHA256)" "$ORFS/lef/$TLEF"
fetch "$MLEF" "$(pin_of MLEF_SHA256)" "$ORFS/lef/$MLEF"

# OpenROAD links a design only against LEF cells, which the synthetic test
# library has none of: abstracts with its cell and pin names, and no meaning
# beyond them.
{
    cat <<'LEF'
VERSION 5.8 ;
UNITS
  DATABASE MICRONS 1000 ;
END UNITS
LAYER m1
  TYPE ROUTING ;
  DIRECTION HORIZONTAL ;
  PITCH 1.0 ;
  WIDTH 0.1 ;
END m1
SITE unit
  CLASS CORE ;
  SIZE 1.0 BY 1.0 ;
END unit
LEF
    for cell in "INV A ZN" "BUF A Z" "NAND2 A B ZN" "MUX2 A B S Z" \
        "DFF CK D Q" "DFFRN CK D RN Q"; do
        read -r -a words <<<"$cell"
        name="${words[0]}"
        printf 'MACRO %s\n  CLASS CORE ;\n  SIZE 8.0 BY 1.0 ;\n  SITE unit ;\n' "$name"
        for pin in "${words[@]:1}"; do
            direction=INPUT
            case "$pin" in Z | ZN | Q) direction=OUTPUT ;; esac
            printf '  PIN %s\n    DIRECTION %s ;\n' "$pin" "$direction"
            printf '    PORT\n      LAYER m1 ;\n      RECT 0.1 0.1 0.2 0.2 ;\n    END\n  END %s\n' "$pin"
        done
        printf 'END %s\n' "$name"
    done
    echo "END LIBRARY"
} >"$work/test.lef"

# capture <name> <digits> <lib> <netlist> <top> <sdc> <lef>...
capture() {
    local name="$1" digits="$2" lib="$3" netlist="$4" top="$5" sdc="$6" tcl="$work/$1.tcl" lef
    shift 6
    {
        for lef in "$@"; do echo "read_lef {$lef}"; done
        echo "read_liberty {$lib}"
        echo "read_verilog {$netlist}"
        echo "link_design $top"
        echo "read_sdc {$sdc}"
        echo "write_sdc -no_timestamp -digits $digits {$OUT/$name.sdc}"
    } >"$tcl"
    "$openroad" -no_init -no_splash -exit "$tcl"
}

echo "openroad $("$openroad" -version)"
echo 'puts "OpenSTA [sta::version]"' >"$work/version.tcl"
"$openroad" -no_init -no_splash -exit "$work/version.tcl"
for design in async_reset comb_mux_adder false_reconverge inv_chain rc_pipeline reg_to_reg; do
    capture "$design" 10 fixtures/chronos_test_stdcells.lib \
        "fixtures/$design/$design.v" "$design" "fixtures/$design/$design.sdc" \
        "$work/test.lef"
done
capture sky130_block 4 "$PDK_DIR/$LIB" \
    chronos-harness/probes/sky130/sky130_block_netlist.v chronos_sky130_block \
    chronos-harness/probes/sky130/sky130_block.sdc \
    "$PDK_DIR/$TLEF" "$PDK_DIR/$MLEF"
