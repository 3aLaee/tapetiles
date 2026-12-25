#!/usr/bin/env bash
# Packs the fixture's trades with the Rust program, verifies the result, and checks that the
# TypeScript reader gets exactly the right numbers out of it.
#
#   scripts/end-to-end.sh target/debug/tapetiles
set -euo pipefail

tapetiles=$(realpath "$1")
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT

fixture=spec/fixtures/synthetic
node -p "JSON.stringify(require('./$fixture/manifest.json').gaps)" > "$work/gaps.json"
"$tapetiles" pack "$fixture"/trades/*.parquet --output "$work/dataset" \
  --source parquet --symbol SYNTH-USD --base SYNTH --quote USD --bin-size 0.5 \
  --gaps "$work/gaps.json" --source-name "Synthetic trades" --synthetic --licence CC0-1.0 \
  --time-column ts --time-unit us --id-column id \
  --side-column side --buy-words 1 --sell-words 2 --unknown-words 0
"$tapetiles" verify "$work/dataset"
TAPETILES_DATASET="$work/dataset" npm test --workspace js -- exact
