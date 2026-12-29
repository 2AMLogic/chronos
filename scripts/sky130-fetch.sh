# shellcheck shell=bash
# shellcheck disable=SC2034 # the pins are read by the sourcing script
# Sourced by the SKY130 probes: the pinned reference Liberty both compare
# against, and the download-and-verify step. The caller sets PDK_DIR.

# The OpenROAD-flow-scripts revision the Liberty and LEF files are pinned to.
ORFS="https://raw.githubusercontent.com/The-OpenROAD-Project/OpenROAD-flow-scripts/b5dceb3c08fd30c9a1c5c0587bc6a57e0392080a/flow/platforms/sky130hd"
LIB="sky130_fd_sc_hd__tt_025C_1v80.lib"
LIB_SHA256="ec0e1067a35c8bf20b11e58d1e8ac53326067e4dac84a125cc1b917a3518d0d9"

# The download in progress, removed however the script ends.
part=""
trap '[[ -z "$part" ]] || rm -f "$part"' EXIT

# fetch <file> <sha256> <url>: downloads the file when absent, then checks
# its hash; a mismatch fails before anything reads the file.
fetch() {
    local file="$1" sha="$2" url="$3" got
    mkdir -p "$PDK_DIR"
    if [[ ! -f "$PDK_DIR/$file" ]]; then
        echo "fetch $file"
        # A file of this run's own, published only when its hash is right,
        # so that runs sharing the cache do not write over each other.
        part="$(mktemp "$PDK_DIR/$file.part.XXXXXX")"
        curl -fsSL --max-time 600 -o "$part" "$url"
        got="$(sha256sum "$part" | cut -d' ' -f1)"
        if [[ "$got" != "$sha" ]]; then
            echo "sha256 mismatch for $file: expected $sha, got $got" >&2
            exit 1
        fi
        chmod 644 "$part"
        mv -f "$part" "$PDK_DIR/$file"
        part=""
    fi
    got="$(sha256sum "$PDK_DIR/$file" | cut -d' ' -f1)"
    if [[ "$got" != "$sha" ]]; then
        echo "sha256 mismatch for $file: expected $sha, got $got" >&2
        echo "remove $PDK_DIR/$file to fetch it again" >&2
        exit 1
    fi
    echo "ok $file $got"
}
