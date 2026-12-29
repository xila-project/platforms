#!/usr/bin/env bash
# Builds a Cortex-M board crate with the identity of the board and without
# local source paths (workspace#59). The build tasks of mise call it.
#
#   tools/dev/build_cortex_m.sh BOARD_DIRECTORY TARGET FEATURES [CARGO_BUILD_ARGUMENTS...]
#
# FEATURES goes to `cargo check` and `cargo build`. It can be empty.

set -eu

directory=$1
target=$2
features=$3
shift 3
build_arguments=("$@")

identity=$(python3 tools/dev/board_identity.py "$directory")
eval "$identity"
# Sets "$@" for the Cargo commands below (tools/dev/path_remapping.py).
remap=$(python3 tools/dev/path_remapping.py shell "$target")
eval "$remap"
# LLVM warns about registers that the `clobber_abi` of corosensei names but these
# FPUs do not have (platforms#430). No lint attribute reaches a code generation
# warning. Check the crate first, so that compiler lints still fail a build that
# denies warnings, then build with warnings allowed.
cargo check --locked --manifest-path "$directory/Cargo.toml" --target "$target" --profile release-embedded \
  --features "$features" "$@"
CARGO_BUILD_WARNINGS=warn cargo build --locked --manifest-path "$directory/Cargo.toml" --target "$target" \
  --profile release-embedded --features "$features" "$@" ${build_arguments+"${build_arguments[@]}"}
