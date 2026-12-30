#!/bin/sh
set -eu
# Create a native or browser seed image from bundles.lock.json or XILA_BUNDLES_DIR.
profile=$1
bundle=$2
mkdir -p "target/seed/$profile"
bundles="${XILA_BUNDLES_DIR:-}"
if [ -z "$bundles" ]; then
  bundles="target/seed/$profile/bundles"
  rm -rf "$bundles"
  cargo build --locked -p xila-prepare-applications
  python3 tools/prepare_seed.py --profile "$profile" --output "$bundles" \
    --tool "${CARGO_TARGET_DIR:-target}/debug/xila-prepare-applications"
fi
cargo run --locked -p xila-fs-image -- "target/seed/$profile/seed.img" 16777216 --bundle "$bundle" --bundles-dir "$bundles"
