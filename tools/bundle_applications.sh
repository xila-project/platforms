#!/usr/bin/env bash
# Package locally built Wasm guests as unsigned bundles, using each
# application's own packaging/<app>.json and shortcuts from an Applications
# source checkout. Used for locale-specific images (translations are compiled
# into the Wasm), where released bundles only provide the default locale.
#
# usage: bundle_applications.sh <applications-source> <wasm-dir> <output-dir>
# Set XILA_PACKAGE to an existing xila-package binary to skip installing one.
set -euo pipefail

if [[ $# -ne 3 ]]; then
  echo "usage: $0 <applications-source> <wasm-dir> <output-dir>" >&2
  exit 2
fi
source_root="$1"
wasm_dir="$2"
output="$3"
platforms="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

builder="${XILA_PACKAGE:-$("$platforms/tools/dev/install_xila_package.sh")}"

# Refuse to mix new bundles into an existing directory.
mkdir -p "$(dirname "$output")"
mkdir "$output"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT

sort -u "$platforms/tools/fs_image/profiles/native.txt" "$platforms/tools/fs_image/profiles/browser.txt" |
  while read -r app; do
    [[ -n "$app" ]] || continue
    source_directory="$stage/$app"
    python3 "$source_root/tools/ci/stage_package.py" \
      --application "$app" --wasm-directory "$wasm_dir" --output "$source_directory"
    "$builder" bundle build "$source_directory" "$output/dev.xila.${app//_/-}"
  done
