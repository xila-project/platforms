#!/usr/bin/env bash
# Creates the raw LittleFS storage image of a board, with the size of the
# `storage` partition of its layout. The image tasks of mise call it.
#
#   tools/dev/board_storage_image.sh BOARD_DIRECTORY BUNDLE none|released IMAGE [FS_IMAGE_ARGUMENTS...]
#
# `released` takes the signed bundles of XILA_BUNDLES_DIR or, when it is not
# set, prepares the released bundles of the profile BUNDLE. `none` is for a
# bundle without a package.

set -euo pipefail

board_directory=$1
bundle=$2
bundle_source=$3
image=$4
shift 4

partition_size=$(nanoflash layout check "$board_directory/layout.toml" --json | python3 -c 'import json, sys; print(next(part["size"] for part in json.load(sys.stdin)["report"]["partitions"] if part["name"] == "storage"))')
output=${image%/*}
if [ -L target/seed ] || [ -L "$output" ]; then
  echo "Refusing a symbolic link in the seed output path" >&2
  exit 1
fi
mkdir -p "$output"
staging=$(mktemp -d "$output/.image.XXXXXXXX")
trap 'rm -rf -- "$staging"' EXIT
bundles=$staging
if [ "$bundle_source" = released ]; then
  bundles="${XILA_BUNDLES_DIR:-}"
  if [ -z "$bundles" ]; then
    bundles="$staging/bundles"
    cargo build --locked -p xila-prepare-applications
    if ! python3 tools/prepare_seed.py --profile "$bundle" --output "$bundles" \
      --tool "${CARGO_TARGET_DIR:-target}/debug/xila-prepare-applications"; then
      echo "Released bundle preparation failed. Build bundles locally and set XILA_BUNDLES_DIR as described in examples/boards/README.md." >&2
      exit 1
    fi
  fi
fi
cargo run --locked -p xila-fs-image -- "$staging/storage.img" "$((partition_size))" \
  --layout raw --block-size 4096 --bundle "$bundle" --bundles-dir "$bundles" "$@"
cargo run --locked -p xila-fs-image --bin first_start -- "$staging/storage.img"
python3 -c 'import os, sys; os.replace(sys.argv[1], sys.argv[2])' \
  "$staging/storage.img" "$image"
