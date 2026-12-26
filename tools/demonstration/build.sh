#!/usr/bin/env bash
# Build everything that run.py needs into a new directory: the native example, an
# empty disk image, and the two services as signed packages with a new key.
# usage: build.sh DIRECTORY
#
# The services come from the Applications commit that Cargo.lock locks. Set
# XILA_APPLICATIONS_SOURCE to use another checkout, and XILA_PACKAGE to use an
# existing xila-package program.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../.."
build="$1"
python="$PWD/tools/dev/uv_run.sh"
programs="${CARGO_TARGET_DIR:-target}/debug"
mkdir "$build"
# The build of the native example converts its fonts with this program.
[ -e node_modules/lv_font_conv/lv_font_conv.js ] || npm ci
cargo build --locked -p xila-native-example -p xila-fs-image

# Cargo has the sources of the locked commit, because the runtime uses them.
applications="${XILA_APPLICATIONS_SOURCE:-$(
  cargo metadata --locked --format-version 1 | "$python" python -c '
import json, pathlib, sys
packages = json.load(sys.stdin)["packages"]
print(next(pathlib.Path(package["manifest_path"]).parents[2] for package in packages if package["name"] == "xila-wasm"))'
)}"
cargo build --locked --manifest-path "$applications/Cargo.toml" --target-dir target/demonstration-guests \
  --target wasm32-wasip1 --profile release-wasm -p xila-modbus-mqtt -p xila-sensor-node
package="${XILA_PACKAGE:-$(tools/dev/install_xila_package.sh)}"

"$package" key generate "$build/package.seed" "$build/package.pub"
for application in modbus_mqtt sensor_node; do
  "$python" python "$applications/tools/ci/stage_package.py" --application "$application" \
    --wasm-directory target/demonstration-guests/wasm32-wasip1/release-wasm --output "$build/$application"
  "$package" bundle build "$build/$application" "$build/$application-bundle" --signing-key "$build/package.seed"
  "$package" bundle archive "$build/$application-bundle" "$build/$application.xpk"
done
mkdir "$build/bundles"
"$programs/fs_image" "$build/seed.img" 16777216 --bundle headless --bundles-dir "$build/bundles"
ln "$programs/native_example" "$programs/xila-runtime" "$build/" 2>/dev/null \
  || cp "$programs/native_example" "$programs/xila-runtime" "$build/"
