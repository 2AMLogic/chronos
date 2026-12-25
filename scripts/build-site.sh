#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
DIST_DIR="$ROOT/site/dist"
FIXTURES_DIR="$ROOT/fixtures"

echo "[build-site] compiling chronos-wasm (wasm32-wasip1 --release)..."
RUSTFLAGS="${RUSTFLAGS:-} -C strip=symbols" \
  cargo build --manifest-path "$ROOT/Cargo.toml" \
    -p chronos-wasm \
    --target wasm32-wasip1 \
    --release

WASM_BIN="$TARGET_DIR/wasm32-wasip1/release/chronos_wasm.wasm"
if [[ ! -f "$WASM_BIN" ]]; then
  echo "[build-site] error: expected WASM artifact at $WASM_BIN" >&2
  exit 1
fi

rm -rf "$DIST_DIR"
mkdir -p "$DIST_DIR/assets/wasm" "$DIST_DIR/assets/brand"

cp "$ROOT/site/index.html" "$DIST_DIR/index.html"
cp "$ROOT/site/404.html" "$DIST_DIR/404.html"
cp "$ROOT/site/assets/styles.css" "$DIST_DIR/assets/styles.css"
cp "$ROOT/site/assets/workbench.js" "$DIST_DIR/assets/workbench.js"
cp "$ROOT/site/assets/workbench-worker.js" "$DIST_DIR/assets/workbench-worker.js"
cp "$ROOT/site/assets/brand/"*.webp "$DIST_DIR/assets/brand/"
cp "$WASM_BIN" "$DIST_DIR/assets/wasm/chronos_wasm.wasm"

PRESET_KEYS="$(grep -o 'data-preset="[^"]*"' "$ROOT/site/index.html" | cut -d'"' -f2 | sort -u || true)"
if [[ -z "$PRESET_KEYS" ]]; then
  echo "[build-site] error: no data-preset buttons found in site/index.html" >&2
  exit 1
fi

STAGED_FIXTURES="$DIST_DIR/assets/fixtures"
mkdir -p "$STAGED_FIXTURES"
cp "$FIXTURES_DIR/chronos_test_stdcells.lib" "$STAGED_FIXTURES/"

for key in $PRESET_KEYS; do
  mkdir -p "$STAGED_FIXTURES/$key"
  for ext in v sdc spef; do
    src="$FIXTURES_DIR/$key/$key.$ext"
    if [[ -f "$src" ]]; then
      cp "$src" "$STAGED_FIXTURES/$key/"
    elif [[ "$ext" != "spef" ]]; then
      echo "[build-site] error: preset $key has no fixtures/$key/$key.$ext" >&2
      exit 1
    fi
  done
done

WASM_BYTES="$(wc -c < "$DIST_DIR/assets/wasm/chronos_wasm.wasm" | tr -d ' ')"
echo "[build-site] staged $DIST_DIR (chronos_wasm.wasm: ${WASM_BYTES} bytes; fixture presets: ${PRESET_KEYS//$'\n'/ })"
