#!/usr/bin/env bash
# Builds the program that the emulator test of the STM32F746G-DISCO runs from the
# code store: the `stored.c` fixture of the Core revision in Cargo.lock.
#
#   build_stored_program.sh ADDRESS STARTUP_ACCESSOR OUTPUT
#
# ADDRESS is the one of the image in the store. The image cannot run at another one.
# STARTUP_ACCESSOR is the fixed address of `native_loader::startup_accessor` in the
# firmware, with the low bit set for Thumb. The firmware refuses another address, so
# the test also checks the placement in `build.rs` of the board.
set -euo pipefail

address=$1
startup_accessor=$2
output=$3
# The linker and objcopy of the Rust toolchain (component `llvm-tools`).
tools="$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin"
loader=$(cargo metadata --locked --format-version 1 | python3 -I -c '
import json, pathlib, sys
packages = json.load(sys.stdin)["packages"]
print(next(pathlib.Path(package["manifest_path"]).parent
           for package in packages if package["name"] == "xila-native-loader"))')

mkdir -p "$(dirname "$output")"
clang --target=thumbv7em-none-eabihf -mcpu=cortex-m7 -mfpu=fpv5-sp-d16 -mfloat-abi=hard \
    -std=c11 -Os -fPIC -ffreestanding -fvisibility=hidden \
    -I "$loader/../abi/application/include" -c "$loader/fixtures/stored.c" -o "$output.o"
# LLD has no READONLY attribute.
sed 's/ (READONLY)//' "$loader/fixtures/stored.ld" > "$output.ld"
"$tools/rust-lld" -flavor gnu -shared -z notext -Bsymbolic --no-dynamic-linker \
    --build-id=none -z max-page-size=16 --apply-dynamic-relocs \
    --defsym=EXECUTION_BASE="$address" --defsym=DATA_BASE="$address" \
    --defsym=XILA_CURRENT_STARTUP="$startup_accessor" \
    -T "$output.ld" "$output.o" -o "$output"
# The linker wrote the final addresses: the loader refuses a writable section.
"$tools/llvm-objcopy" --strip-all \
    --set-section-flags .data.rel.ro=alloc,readonly,contents \
    --set-section-flags .dynamic=alloc,readonly,contents "$output"
