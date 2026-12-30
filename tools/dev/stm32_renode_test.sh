#!/bin/sh
set -eu
# Build the STM32F746G-DISCO firmware with one test feature and run it in Renode.
flag=$1
feature=$2
output=$3
identity=$(python3 tools/dev/board_identity.py examples/boards/stm32f746g-discovery)
eval "$identity"
# Sets "$@" for the Cargo command below (tools/dev/path_remapping.py).
remap=$(python3 tools/dev/path_remapping.py shell thumbv7em-none-eabihf)
eval "$remap"
CARGO_BUILD_WARNINGS=warn cargo build --locked -p xila-board-stm32f746g-discovery --target thumbv7em-none-eabihf \
  --profile release-embedded "$@" --features "$feature"
python3 tools/dev/renode_smoke.py "$flag" "$(command -v renode)" \
  "${CARGO_TARGET_DIR:-target}/thumbv7em-none-eabihf/release-embedded/stm32f746g_discovery" \
  "$output"
