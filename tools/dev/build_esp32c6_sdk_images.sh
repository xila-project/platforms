#!/usr/bin/env bash
# Builds the two native SDK example images that the ESP32-C6 QEMU smoke test
# installs into the emulator's file system (tools/dev/espressif_smoke.py):
#
#   target/espressif-emulator/esp32-c6-qemu-sdk-images/hello.elf
#     the SDK's `hello` example for riscv32imac-unknown-none-elf: the image
#     the ESP32-C6 loader runs from its executable memory;
#   target/espressif-emulator/esp32-c6-qemu-sdk-images/hello-zbb.elf
#     the same example built for rv32imac_zbb, an extension the ESP32-C6
#     lacks: the loader refuses it with its RISC-V architecture error.
#
# Both images come from the SDK's own example and CMake toolchain file (the
# SDK ships them under share/xila/example/hello), built by `setup:native-sdk`
# from the Core revision in Cargo.lock. They are stripped because the
# developer-only handler loads whole files within its 64 KiB file limit.
#
# Needs Clang, LLVM, LLD, CMake and a RISC-V bare-metal GCC with the target's
# 32-bit libraries. CI installs them with ci:packages-espressif-sdk-riscv,
# except CMake, which the runner image has.
set -euo pipefail

target=riscv32imac-unknown-none-elf
sdk=$(mise run --quiet setup:native-sdk "$target")
example="$sdk/share/xila/example/hello"
output="$PWD/target/espressif-emulator/esp32-c6-qemu-sdk-images"
build="$output/build"
mkdir -p "$output"

# Debian installs the LLVM tools in a versioned directory off the PATH; ask
# Clang where they are, as tools/sdk/build.py does.
llvm_tool() {
    local found
    found=$(clang -print-prog-name="$1")
    if [[ -x $found ]]; then
        printf '%s\n' "$found"
    else
        command -v "$1"
    fi
}
readelf=$(llvm_tool llvm-readelf)
strip=$(llvm_tool llvm-strip)

# The developer-only handler reads whole files, so the images must fit its
# 64 KiB file limit once stripped.
file_limit=65536

build_example() {
    local name=$1
    shift
    cmake --fresh -S "$example" -B "$build/$name" \
        -DCMAKE_TOOLCHAIN_FILE="$sdk/cmake/xila-toolchain.cmake" \
        -DCMAKE_BUILD_TYPE=MinSizeRel "$@"
    cmake --build "$build/$name" --target hello
    cp "$build/$name/hello.elf" "$output/$name.elf"
    "$strip" "$output/$name.elf"
    local size
    size=$(stat -c %s "$output/$name.elf")
    if (( size > file_limit )); then
        echo "$name.elf is $size bytes, over the loader's $file_limit-byte file limit." >&2
        exit 1
    fi
    echo "$name.elf: $size bytes"
}

build_example hello

# The refused image: the same example, compiled for an ISA extension the
# ESP32-C6 does not have. CMAKE_PROJECT_INCLUDE adds the flag after the
# toolchain file's own -march, so the last one wins.
printf 'add_compile_options(-march=rv32imac_zbb)\n' > "$output/hello-zbb.cmake"
build_example hello-zbb -DCMAKE_PROJECT_INCLUDE="$output/hello-zbb.cmake"

# Both images must keep the C6's e_flags (compressed, soft-float code): the
# loader's flag check passes them, so the zbb image is refused by the
# architecture check, not by the flag check.
for name in hello hello-zbb; do
    flags=$("$readelf" -h "$output/$name.elf" | sed -n 's/.*Flags: *//p')
    if [[ $flags != *RVC* || $flags == *float* ]]; then
        echo "$name.elf has unexpected e_flags: $flags" >&2
        exit 1
    fi
    value=$("$readelf" --arch-specific "$output/$name.elf" | sed -n 's/.*Value: \(rv[^ ]*\).*/\1/p')
    if [[ -z $value ]]; then
        echo "$name.elf declares no RISC-V architecture attribute" >&2
        exit 1
    fi
    echo "$name.elf architecture: $value"
done
# The loadable image must stay within the extensions the ESP32-C6 firmware has;
# the refused image must declare the absent zbb extension.
value=$("$readelf" --arch-specific "$output/hello.elf" | sed -n 's/.*Value: \(rv[^ ]*\).*/\1/p')
if [[ $value =~ _(f|d|zbb|zcf|zcd)[0-9] ]]; then
    echo "hello.elf declares an extension the ESP32-C6 lacks: $value" >&2
    exit 1
fi
value=$("$readelf" --arch-specific "$output/hello-zbb.elf" | sed -n 's/.*Value: \(rv[^ ]*\).*/\1/p')
if [[ $value != *zbb* ]]; then
    echo "hello-zbb.elf does not declare zbb: $value" >&2
    exit 1
fi
echo "SDK images: $output/hello.elf, $output/hello-zbb.elf"
