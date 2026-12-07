#!/usr/bin/env sh
# Self-contained build: cargo registry/cache and target live inside the repo.
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
export CARGO_HOME="$ROOT/.cargo"
export CARGO_TARGET_DIR="$ROOT/target"
mkdir -p "$ROOT/.local/tmp"
export TMP="$ROOT/.local/tmp"
export TEMP="$ROOT/.local/tmp"
cd "$ROOT"
cargo build "$@"
