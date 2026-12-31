#!/usr/bin/env bash
# Builds an Espressif board crate of examples/boards and merges the bootloader,
# the board's partition table and the firmware into one flash image:
# target/espressif-emulator/BOARD-flash.bin, next to a copy of the firmware,
# target/espressif-emulator/BOARD.elf, for `espflash flash`.
#
#   tools/dev/build_espressif_image.sh ESPFLASH_VERSION RUST_VERSION ESP_GCC_VERSION BOARD [elf|application|check|clippy] [CARGO_ARGUMENTS...]
#
# BOARD is a folder in examples/boards.
#
# `check` runs `cargo check` on the shared firmware package with the build
# settings of BOARD, and makes no firmware. The caller selects the features of
# the firmware and of its chip dependencies.
#
# `clippy` is `check` with Clippy, and with warnings denied, for the shared
# firmware package only. It works for the RISC-V boards only.
#
# Xtensa boards need the `esp` toolchain from `mise run setup:espressif-rust`.
# RISC-V boards need the stable RISC-V targets and Clang for LittleFS.
#
# With XILA_CHECK_LITERAL_LOADS=1, an Xtensa build also checks the Rust machine
# code for the wrong literal loads of xila-project/platforms#432
# (tools/dev/literal_loads.awk) and fails when it finds one. With link-time
# optimization and debug information the check is slow: the
# `check:*-literal-loads` tasks build without debug information.
#
# With XILA_RELEASE_IMAGE=1, an Xtensa build leaves the source locations out of
# the panic messages (decision 0115). The `release:*` tasks set it. A RISC-V
# build ignores it: the option needs the compiler of the Xtensa boards.
#
# XILA_FIRMWARE_NAME replaces BOARD in the names of the output files, so that
# a check build does not replace the firmware of `build:BOARD`.
set -euo pipefail

if (( $# < 4 )); then
    echo "Usage: $0 ESPFLASH_VERSION RUST_VERSION ESP_GCC_VERSION BOARD [elf|image|application|check|clippy] [CARGO_ARGUMENTS...]" >&2
    exit 2
fi

espflash_version=$1
rust_version=$2
esp_gcc_version=$3
board=$4
# An optional fifth argument `elf` stops after the firmware ELF, without the
# flash image, and `check` and `clippy` stop after their Cargo command. Every argument after it
# (or after BOARD) goes to Cargo, also to `cargo tree`.
output=image
if [[ ${5:-} == elf || ${5:-} == image || ${5:-} == application || ${5:-} == check || ${5:-} == clippy ]]; then
    output=$5
    shift 5
else
    shift 4
fi
cargo_options=("$@")
cargo_arguments="$* "
directory="examples/boards/$board"
test -f "$directory/Cargo.toml" || { echo "Unknown Espressif board: $board" >&2; exit 2; }
package="xila-board-$board"
cargo_command=build
if [[ "$output" == check || "$output" == clippy ]]; then
    package=xila-firmware-espressif
    cargo_command=$output
fi
binary=${board//-/_}
root="$PWD/target/espressif-emulator"
name=${XILA_FIRMWARE_NAME:-$board}
partition_table="$directory/partitions.csv"
partition_table_offset=0x8000
if [[ -f "$directory/layout.toml" ]]; then
    partition_table="$root/$board-partition-table.bin"
    # The offset of the `partition-table` partition of the layout. The
    # application reads the table at the same offset (esp-bootloader-esp-idf).
    partition_table_offset=$(nanoflash layout check "$directory/layout.toml" --json | python3 -c '
import json, sys
partitions = json.load(sys.stdin)["report"]["partitions"]
print(next(hex(p["offset"]) for p in partitions if p["role"] == "partition-table"))')
    export ESP_BOOTLOADER_ESP_IDF_CONFIG_PARTITION_TABLE_OFFSET=$((partition_table_offset))
fi
# A board with an ESP-IDF bootloader project (tools/dev/build_espressif_bootloader.sh)
# boots with its committed bootloader. The other boards use the bootloader of espflash.
bootloader_arguments=()
if [[ -f "$directory/bootloader/sdkconfig.defaults" ]]; then
    bootloader_arguments=(--bootloader "$directory/bootloader.bin")
fi
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
# The board name and the flash layout that the firmware gives to a host.
identity=$(python3 tools/dev/board_identity.py "$directory")
eval "$identity"

# The C and the Rust compiler both put source paths into the firmware.
# tools/dev/path_remapping.py lists the mappings of both (workspace#59). Each
# build function sets its compiler options.
remap_arguments=()
path_remapping() {
    python3 tools/dev/path_remapping.py "$1" "$target" "${remap_arguments[@]}"
}

# `-ffile-prefix-map` flags for the C compiler. The arguments are extra
# `directory=name` mappings.
c_path_flags() {
    local mappings mapping arguments=()
    # `set -e` does not apply in a command substitution.
    mappings=$(path_remapping c) || return 1
    while IFS= read -r mapping; do
        arguments+=("-ffile-prefix-map=$mapping")
    done <<< "$mappings"
    for mapping in "$@"; do
        arguments+=("-ffile-prefix-map=$mapping")
    done
    printf ' %q' "${arguments[@]}"
}

# Add the Rust mappings to the compiler flags of the build. `CARGO_ENCODED_RUSTFLAGS`
# and `RUSTFLAGS` replace the target flags of every configuration file, so extend
# them if the board or the caller sets one. The `encoded` output starts with
# those flags.
remap_rust_paths() {
    local flags
    if [[ -n ${CARGO_ENCODED_RUSTFLAGS+set}${RUSTFLAGS+set} ]]; then
        flags=$(path_remapping encoded)
        export CARGO_ENCODED_RUSTFLAGS=$flags
    else
        flags=$(path_remapping config)
        build_args+=(--config "$flags")
    fi
}

# Add compiler flags for the target crates to those of the build. Cargo takes
# the flags from CARGO_ENCODED_RUSTFLAGS, which holds the flags of RUSTFLAGS
# after remap_rust_paths, or from the target configuration.
add_rust_flags() {
    local flag
    if [[ -n ${CARGO_ENCODED_RUSTFLAGS:-} ]]; then
        for flag in "$@"; do
            CARGO_ENCODED_RUSTFLAGS+=$'\x1f'"$flag"
        done
        export CARGO_ENCODED_RUSTFLAGS
    else
        build_args+=(--config "target.$target.rustflags=[$(printf '"%s",' "$@")]")
    fi
}

# Cargo of a rustup toolchain. With XILA_MBX=1, which continuous integration
# sets for its build cache, mr-boxington runs it, as the mise Cargo wrapper does
# for the host toolchain. mbx takes the Cargo to run from CARGO: without it, it
# can run the Cargo of another toolchain that is first on PATH.
toolchain_cargo() {
    local toolchain=$1 cargo_path
    shift
    if [[ ${XILA_MBX:-0} == 1 ]]; then
        cargo_path=$(rustup which --toolchain "$toolchain" cargo)
        CARGO=$cargo_path rustup run "$toolchain" mbx "$@"
    else
        rustup run "$toolchain" cargo "$@"
    fi
}

# Whether the shared firmware package has the feature $1. Cargo resolves the
# features, so the default features of the board count too.
has_feature() {
    [[ ",$firmware_features," == *",$1,"* ]]
}

# A native program and a Python script run on their own stack in the main task, and
# the scheduler of the radio takes this for an overflow (platforms#946). The
# watchpoint at the end of each stack stays on. The firmware build script refuses
# these programs with `wifi` without this option. The other images keep the check.
resolve_firmware_features() {
    firmware_features=$(rustup run "$toolchain" cargo tree --locked -p "$package" --target "$target" \
        -e normal -i xila-firmware-espressif --depth 0 -f '{f}' "${cargo_options[@]}")
    if has_feature stackful; then
        export ESP_RTOS_CONFIG_STACK_POINTER_RANGE_CHECK=false
    fi
}

prepare_native_sdk() {
    if [[ -z ${XILA_SDK_DIRECTORY:-} ]]; then
        XILA_SDK_DIRECTORY=$(mise run --quiet setup:native-sdk "$1")
        export XILA_SDK_DIRECTORY
    fi
}

# esp-hal keeps the code that runs while the flash cache is off in internal RAM.
# At `opt-level` "z" the compiler outlines code into functions in flash, and the
# link fails with "prohibited cross reference from '.rwtext.checked'" on the
# ESP32, the ESP32-S3 and the ESP32-P4. The ESP32-C6 links at "z", and the
# override costs it RAM, so only the other chips build esp-hal at level 2
# (decision 0052). A Cargo profile cannot set a level for one target, so the
# override comes through `--config`.
optimize_esp_hal() {
    build_args+=(--config 'profile.release-embedded.package.esp-hal.opt-level=2')
}

# Apply -s32c1i through the profile so xtensa-lx-rt can preserve SCOMPARE1 for
# the precompiled radio code (platforms#208).
disable_s32c1i_in_profile() {
    build_args+=(
        -Zprofile-rustflags
        --config 'profile.release-embedded.rustflags=["-C","target-feature=-s32c1i"]'
        --config 'profile.release-embedded.build-override.rustflags=[]'
        --config 'profile.release-embedded.package.xtensa-lx-rt.rustflags=[]'
    )
}

# The Wi-Fi build of the classic ESP32 boards. CARGO_ENCODED_RUSTFLAGS replaces
# the target flags of .cargo/config.toml, so it carries the flags that stay on.
# Link-time optimization is off, so that the runtime links as machine code and
# the final compiler does not assemble it again with the disabled instruction
# set.
esp32_radio_build() {
    export CARGO_ENCODED_RUSTFLAGS=$'-C\x1fllvm-args=-mfix-esp32-psram-cache-issue -mfix-esp32-psram-cache-strategy=memw\x1f--cfg\x1fsha2_backend_soft="compact"'
    build_args+=(--config 'profile.release-embedded.lto="off"')
    disable_s32c1i_in_profile
}

# The directory of the Espressif clang in the toolchain ESP_ROOT. espup can keep
# the clang of an older toolchain next to the current one: take the newest.
esp_clang_directory() {
    local directory
    directory=$(printf '%s\n' "$1"/xtensa-esp32-elf-clang/*/esp-clang | sort -V | tail -n 1)
    [[ -d $directory/lib ]] || {
        echo "Expected the Espressif clang in $1/xtensa-esp32-elf-clang; run mise run setup:espressif-rust." >&2
        return 1
    }
    printf '%s\n' "$directory"
}

# Keep the performance code of the Wi-Fi libraries in flash (decision 0123). It
# runs in the Wi-Fi task, never while the flash cache is off. On the ESP32 the
# code RAM is separate, so the option gives no byte to the heap or the stack.
# esp-hal refuses the option on a chip without Wi-Fi.
place_wifi_code_in_flash() {
    case "$chip" in
        esp32s3|esp32c3|esp32c6) export ESP_HAL_CONFIG_PLACE_WIFI_FAST_PATH_IN_FLASH=true ;;
    esac
}

build_xtensa() {
    local compiler esp_root gcc_bin target_environment source_path_flags
    local compiler_arguments=()
    # Espressif Rust 1.100 can narrow a literal load in the Rustls handshake
    # parser (platforms#432). The final link-time optimization generates that
    # code. Pass the workaround only to the Plus binary, never to its build
    # script, the other boards or a build without the HTTPS client. The
    # firmware contains the client only with a publisher key (decision 0079),
    # and the option changes the code of the whole binary. The firmware build
    # script refuses an Xtensa build with the client without
    # XILA_XTENSA_COMBINER_DISABLED=1. Only this script sets the variable, so
    # that a value left in the shell of the caller cannot hide a build without
    # the option. `cargo check` generates no machine code and needs no option.
    unset XILA_XTENSA_COMBINER_DISABLED
    if [[ $cargo_command == check ]]; then
        export XILA_XTENSA_COMBINER_DISABLED=1
    fi
    if [[ $board == wt32-sc01-plus && $cargo_command == build && -n ${XILA_TLS_ANCHOR_PUBLIC_KEY:-} ]] &&
        [[ " $cargo_arguments" != *" --no-default-features "* ||
           $cargo_arguments =~ (^|[[:space:],=/]|-F)(default|transport_layer_security)([[:space:],]|$) ||
           " $cargo_arguments" == *" --all-features "* ]]; then
        build_args[0]=rustc
        build_args+=(--bin "$binary")
        compiler_arguments=(-- -Cllvm-args=-combiner-disabled)
        export XILA_XTENSA_COMBINER_DISABLED=1
    fi
    optimize_esp_hal
    place_wifi_code_in_flash
    toolchain=esp
    compiler=$(rustup which --toolchain esp rustc)
    case "$("$compiler" --version)" in
        *"($rust_version.0)") ;;
        *) echo "Expected the Espressif Rust toolchain $rust_version.0; run mise run setup:espressif-rust." >&2; exit 1 ;;
    esac
    esp_root=${compiler%/bin/rustc}
    gcc_bin="$esp_root/xtensa-esp-elf/esp-$esp_gcc_version/xtensa-esp-elf/bin"
    test -x "$gcc_bin/xtensa-$chip-elf-gcc" || {
        echo "Expected Xtensa GCC $esp_gcc_version in $gcc_bin." >&2; exit 1
    }
    local clang_directory
    clang_directory=$(esp_clang_directory "$esp_root") || exit 1
    # The WAMR build needs Espressif's clang for Xtensa. Default to the clang of
    # the pinned esp toolchain when the caller did not set WAMR_ESP_CLANG.
    if [[ -z ${WAMR_ESP_CLANG:-} ]]; then
        export WAMR_ESP_CLANG="$clang_directory/bin/clang"
    fi

    resolve_firmware_features
    export PATH="$gcc_bin:$PATH"
    target_environment=${target//-/_}
    # Use Espressif's libclang and keep bindgen off the host's C library headers.
    export LIBCLANG_PATH="$clang_directory/lib"
    export "CC_$target_environment=xtensa-$chip-elf-gcc"
    remap_arguments=(--compiler "$compiler" --build-std)
    source_path_flags=$(c_path_flags "$esp_root=/toolchain/esp")
    export "CFLAGS_$target_environment=$c_flags$source_path_flags"
    export "BINDGEN_EXTRA_CLANG_ARGS_$target_environment=-ffreestanding"
    # bindgen passes no `--target` for host builds, such as the LVGL bindings
    # that the WebAssembly runtime's build script reads, and Espressif's
    # libclang defaults to a 32-bit target: name the host explicitly.
    local host
    host=$(rustup run esp rustc -vV | sed -n 's/^host: //p')
    export "BINDGEN_EXTRA_CLANG_ARGS_${host//-/_}=--target=$host"
    if [[ "$chip" == esp32s3 ]] && has_feature native-linked; then
        prepare_native_sdk xtensa-esp32s3-elf
    fi
    remap_rust_paths
    if [[ ${XILA_RELEASE_IMAGE:-0} == 1 ]]; then
        # The locations cost 30 KB to 90 KB of flash. The message keeps its
        # text and has the addresses of the calls, and the release holds the ELF
        # file that gives their lines.
        add_rust_flags -Zlocation-detail=none
    fi
    # Stable Cargo needs to parse the workspace manifest for other targets.
    if [[ ${XILA_CHECK_LITERAL_LOADS:-0} == 1 ]]; then
        # Print the machine code of every target crate after instruction
        # selection, with one LLVM thread per compiler process so that the
        # lines of parallel codegen units do not mix (literal_loads.awk).
        # Cargo prints the stored output of crates that it does not compile
        # again, so a build that reuses compiled crates is checked too.
        add_rust_flags -C llvm-args=-print-after=finalize-isel -Zunstable-options --jobs-backend=1
        CC_SHELL_ESCAPED_FLAGS=1 toolchain_cargo esp "${build_args[@]}" --target "$target" \
            -Zbuild-std=core,alloc -Zbuild-std-features=optimize_for_size "${compiler_arguments[@]}" 2>&1 \
            | awk -f tools/dev/literal_loads.awk
    else
        CC_SHELL_ESCAPED_FLAGS=1 toolchain_cargo esp "${build_args[@]}" --target "$target" \
            -Zbuild-std=core,alloc -Zbuild-std-features=optimize_for_size "${compiler_arguments[@]}"
    fi
    [[ "$output" != check ]] || exit 0
    objdump="$gcc_bin/xtensa-$chip-elf-objdump"
    # Code that runs with the flash cache off must not refer to flash. GNU ld
    # does not find a reference to a local symbol (decision 0052).
    python3 tools/ci/flash_cache_references.py --objdump "$objdump" --chip "$chip" \
        "$CARGO_TARGET_DIR/$target/release-embedded/$binary"
    # An image without the compiler workaround must hold no Rustls message code,
    # which has the literal loads of platforms#432. `mqtt` is the exception: the
    # MQTT client of Core links its TLS stream also without a publisher key. No
    # TLS service exists then, so that code cannot run.
    local message_symbols
    message_symbols=$("${objdump%objdump}nm" "$CARGO_TARGET_DIR/$target/release-embedded/$binary" |
        awk '/6rustls4msgs/ { count++ } END { print count + 0 }')
    if [[ ${XILA_XTENSA_COMBINER_DISABLED:-0} != 1 && " $cargo_arguments" != *mqtt* && $message_symbols != 0 ]]; then
        echo "This image has TLS code but not the compiler workaround of platforms#432." >&2
        exit 1
    fi
}

build_riscv() {
    local target_environment=${target//-/_} compiler source_path_flags
    local c_flags_variable=CFLAGS_$target_environment
    place_wifi_code_in_flash
    toolchain=$rust_version
    resolve_firmware_features
    compiler=$(rustup which --toolchain "$toolchain" rustc)
    remap_arguments=(--compiler "$compiler")
    export "CC_$target_environment=clang"
    source_path_flags=$(c_path_flags)
    export "$c_flags_variable=${!c_flags_variable-}$source_path_flags"
    remap_rust_paths
    local lint_arguments=()
    if [[ "$output" == clippy ]]; then
        # Without `--no-deps`, Clippy also lints each workspace dependency.
        lint_arguments=(-- --no-deps -D warnings)
    fi
    CC_SHELL_ESCAPED_FLAGS=1 toolchain_cargo "$toolchain" "${build_args[@]}" --target "$target" \
        "${lint_arguments[@]}"
    [[ "$output" != check && "$output" != clippy ]] || exit 0
}

# The ESP32 compare-and-set instruction (S32C1I) must not access PSRAM.
# Check for a write to SCOMPARE1 followed by S32C1I. The disassembler also
# reads the literal pools that the linker places after the code of each
# function, and pool bytes can decode as these instructions on their own
# (platforms#479), so esp32_atomics.awk skips only the runs of the
# disassembly whose label is known data (an object symbol of `objdump -t`,
# a `sym_*` marker, or a listed `.literal` name such as `idle_hook_fn`) and
# reports the skipped runs and bytes on stderr. Every other run is scanned,
# and the window after a write to SCOMPARE1 continues across a label that is
# not a function symbol, so an unknown label can only cause a visible false
# positive. Code without a symbol directly after a known data label is
# skipped with it (see the limit in esp32_atomics.awk). For a Rust symbol it
# also counts only the instructions inside the code range that the symbol
# table gives. The third operand of S32C1I is
# the byte offset of the access (0 to 1020, in steps of 4), not a shift, so
# the operand value cannot separate code from a pool constant.
check_esp32_atomics() {
    local elf=$1 allowed=xila_esp32_hardware_compare_and_set offenders
    local symbols="$CARGO_TARGET_DIR/esp32-atomics-symbols.txt"
    local disassembly="$CARGO_TARGET_DIR/esp32-atomics-disassembly.txt"
    "$objdump" -t "$elf" > "$symbols"
    "$objdump" -d --no-show-raw-insn "$elf" > "$disassembly"
    offenders=$(awk -v allowed="$allowed" -f tools/dev/esp32_atomics.awk "$symbols" "$disassembly")
    rm -f "$symbols" "$disassembly"
    if [[ -n "$offenders" ]]; then
        echo "Unexpected ESP32 compare-and-set use or context handling:" >&2
        echo "$offenders" >&2
        exit 1
    fi
    echo "Atomics: checked the ESP32 compare-and-set instruction and interrupt context"
}

# The rwtext_hook.x patterns name the WAMR interpreter function exactly. A
# renamed function or a changed section name would put it back in flash
# without an error, so check its address after the link.
check_wamr_instruction_ram() {
    local elf=$1 symbol=wasm_interp_call_func_bytecode address
    # Derive nm from the global objdump path: gcc_bin is local to build_xtensa.
    # awk reads all input, so nm never gets SIGPIPE under pipefail.
    address=$("${objdump%objdump}nm" "$elf" | awk -v symbol="$symbol" '$3 == symbol && !found { print $1; found = 1 }')
    if [[ -z "$address" ]]; then
        echo "WAMR: no classic interpreter in this build"
        return
    fi
    if (( 16#$address < 16#40080000 || 16#$address >= 16#400a0000 )); then
        echo "$symbol is at 0x$address, outside instruction RAM. Check rwtext_hook.x." >&2
        exit 1
    fi
    echo "WAMR: $symbol is in instruction RAM at 0x$address"
}

# Keep LVGL's software blend loops fast while the rest of LVGL builds at
# opt-level = "s" (platforms#389). Set here instead of `.cargo/config.toml` so
# desktop and browser builds keep their profile optimization level.
export LVGL_SOFTWARE_BLEND_OPTIMIZATION_LEVEL="${LVGL_SOFTWARE_BLEND_OPTIMIZATION_LEVEL:-2}"

# RAM is the first design priority, so keep the switch tables and the merged
# constants in flash (decision 0086). Code that runs while the flash cache is
# off must not read them there: a violation crashes the board with a cache
# error. LLD rejects such a reference when it links the RISC-V boards, and
# build_xtensa runs flash_cache_references.py for the Xtensa boards.
export ESP_HAL_CONFIG_PLACE_SWITCH_TABLES_IN_RAM=false

# Extra C compiler flags of an Xtensa board.
c_flags=
# The Montserrat sizes of the 3.5 inch panel of the WT32 boards (165 dots per
# inch). The default sizes of Core, 10, 14, 18 and 28, are for a lower density.
wt32_font_sizes=12,16,20,28
# The network stack of the WT32 boards remembers 32 neighbors, not 8. With more
# active hosts than entries, a connection can wait for more than one second. One
# entry uses 40 bytes of the heap, and these boards have PSRAM
# (xila-project/core#1683).
wt32_neighbor_count=32
# rustup selects the toolchain (toolchain_cargo): the mise Cargo wrapper is
# host-only.
build_args=("$cargo_command" --locked -p "$package" --profile release-embedded "$@")
# The flash size must match the board's partition table. Boards that do not
# set a flash frequency use espflash's default for the chip.
flash_frequency_arguments=()
flash_mode=dio
flash_size=4mb
check_atomics=0
case "$board" in
    esp32-s3-qemu)
        chip=esp32s3
        target=xtensa-esp32s3-none-elf
        build_xtensa
        ;;
    wt32-sc01)
        chip=esp32
        target=xtensa-esp32-none-elf
        # WT32-SC01 modules ship with ESP32 revision v1.0 silicon, older than
        # esp-hal's default minimum (v3.0). The PSRAM cache workaround in
        # .cargo/config.toml covers the revision v1 erratum.
        export ESP_HAL_CONFIG_MIN_CHIP_REVISION=100
        # Include the board's instruction RAM placement for WAMR.
        export ESP_HAL_CONFIG_USE_RWTEXT_LD_HOOK=true
        export XILA_FONT_SIZES="${XILA_FONT_SIZES:-$wt32_font_sizes}"
        export SMOLTCP_IFACE_NEIGHBOR_CACHE_COUNT=$wt32_neighbor_count
        if [[ ${XILA_ESP32_RADIO_BUILD:-0} == 1 ]]; then
            esp32_radio_build
        fi
        # The same workaround for the C code (LittleFS, LVGL): it may be given
        # PSRAM memory, as the heap uses PSRAM for large allocations. Its
        # atomic operations, if it ever has any, call the functions of
        # xila-drivers-espressif, as Rust's do, instead of using S32C1I.
        c_flags="-mfix-esp32-psram-cache-issue -mfix-esp32-psram-cache-strategy=memw -mdisable-hardware-atomics"
        build_xtensa
        check_atomics=1
        ;;
    esp32-generic)
        chip=esp32
        target=xtensa-esp32-none-elf
        # Development boards carry ESP32 revisions from v1.0 on.
        export ESP_HAL_CONFIG_MIN_CHIP_REVISION=100
        # The Rust code takes no S32C1I instruction (.cargo/config.toml). The
        # C code (LittleFS, WAMR) gets the same rule, so the atomics check
        # below passes. This image does not use PSRAM.
        c_flags="-mdisable-hardware-atomics"
        if [[ ${XILA_ESP32_RADIO_BUILD:-0} == 1 ]]; then
            esp32_radio_build
        fi
        build_xtensa
        check_atomics=1
        ;;
    esp32-s3-generic)
        chip=esp32s3
        target=xtensa-esp32s3-none-elf
        # The opt-in `psram` feature adds the PSRAM to the heap, so no atomic
        # operation may use the compare-and-set instruction on it. The build
        # disables the instruction for every feature set, as the WT32-SC01
        # Plus does, so that the checked Wi-Fi configuration stays the same.
        # The check below verifies the result in the ELF.
        export CARGO_ENCODED_RUSTFLAGS=$'--cfg\x1fsha2_backend_soft="compact"\x1f--cfg\x1fgetrandom_backend="custom"'
        disable_s32c1i_in_profile
        # The C code may be given PSRAM memory. With this flag its atomic
        # operations, if it ever has any, call the functions of
        # xila-drivers-espressif instead of using S32C1I.
        c_flags="-mdisable-hardware-atomics"
        build_xtensa
        check_atomics=1
        ;;
    wt32-sc01-plus)
        chip=esp32s3
        target=xtensa-esp32s3-none-elf
        # The module's flash reads in quad I/O at 80 MHz, twice as fast as
        # dual I/O for code and read-only data that miss the cache.
        flash_mode=qio
        flash_frequency_arguments=(--flash-freq 80mhz)
        flash_size=16mb
        export XILA_FONT_SIZES="${XILA_FONT_SIZES:-$wt32_font_sizes}"
        export SMOLTCP_IFACE_NEIGHBOR_CACHE_COUNT=$wt32_neighbor_count
        # The board adds its PSRAM to the heap, so no atomic operation may use
        # the compare-and-set instruction on it. Apply -s32c1i through the
        # profile so xtensa-lx-rt can preserve SCOMPARE1 for the precompiled
        # radio code (platforms#208), as the Wi-Fi build of the classic board
        # does. Unlike that build, this one keeps link-time optimization: the
        # check below runs on every build of this board and verifies the
        # SCOMPARE1 saves in the final ELF, and this toolchain's assembler
        # accepts the SCOMPARE1 accesses of the runtime with the feature
        # disabled. Disabling the optimization costs 356 KiB of flash here.
        # CARGO_ENCODED_RUSTFLAGS replaces the target flags of
        # .cargo/config.toml, so it carries the flags that stay on for every
        # unit.
        export CARGO_ENCODED_RUSTFLAGS=$'--cfg\x1fsha2_backend_soft="compact"\x1f--cfg\x1fgetrandom_backend="custom"'
        disable_s32c1i_in_profile
        # The C code may be given PSRAM memory, as the heap uses PSRAM for
        # large allocations. With this flag its atomic operations, if it ever
        # has any, call the functions of xila-drivers-espressif, as Rust's do,
        # instead of using S32C1I.
        c_flags="-mdisable-hardware-atomics"
        build_xtensa
        check_atomics=1
        ;;
    esp32-c3-qemu|esp32-c3-generic)
        chip=esp32c3
        target=riscv32imc-unknown-none-elf
        build_riscv
        ;;
    esp32-c6-generic)
        chip=esp32c6
        target=riscv32imac-unknown-none-elf
        build_riscv
        ;;
    esp32-c6-qemu)
        chip=esp32c6
        target=riscv32imac-unknown-none-elf
        # platforms#130: QEMU rounds down the ROM's DIO address and dummy
        # phases separately, shifting flash reads. Use espflash's default
        # again once the pinned QEMU release contains the fix.
        flash_mode=qio
        prepare_native_sdk "$target"
        build_riscv
        ;;
    esp32-p4-function-ev-board)
        chip=esp32p4
        target=riscv32imafc-unknown-none-elf
        flash_size=16mb
        # LittleFS (littlefs2-sys) takes its compiler flags from Core
        # (core#801, core#808), which exports the single-float ABI of the target.
        optimize_esp_hal
        build_riscv
        ;;
    *)
        # A board can keep its settings in its folder (platforms#659).
        if [[ ! -f "$directory/image.sh" ]]; then
            echo "No image settings for the Espressif board $board." >&2; exit 2
        fi
        # The board must set these two itself: the defaults above are not for it.
        unset flash_mode flash_size
        # shellcheck source=/dev/null
        source "$directory/image.sh"
        if [[ $target == xtensa-* ]]; then
            build_xtensa
        else
            build_riscv
        fi
        if [[ $chip == esp32 ]]; then
            check_atomics=1
        fi
        ;;
esac

if [[ $check_atomics == 1 ]]; then
    check_esp32_atomics "$CARGO_TARGET_DIR/$target/release-embedded/$binary"
fi
if [[ $board == wt32-sc01 ]]; then
    check_wamr_instruction_ram "$CARGO_TARGET_DIR/$target/release-embedded/$binary"
fi

# The component inventory of the release resolves the packages of this build
# (tools/ci/inventory.py).
mkdir -p target/build-record
printf '%s\n' "$toolchain" "$target" "$package" "$@" > "target/build-record/$name"

mkdir -p "$root"
# nanoflash owns board layouts for physical boards (#145). Keep espflash for QEMU image builds.
if [[ -f "$directory/layout.toml" ]]; then
    nanoflash layout write "$directory/layout.toml" --format espressif --output "$partition_table"
fi
cp "$CARGO_TARGET_DIR/$target/release-embedded/$binary" "$root/$name.elf"

if [[ "$output" == elf ]]; then
    echo "Firmware: $root/$name.elf"
    exit 0
fi

if [[ "$output" == application ]]; then
    application="$root/$name-application.bin"
    "$root/tools/espflash-$espflash_version/espflash" save-image --skip-update-check \
        --chip "$chip" --flash-size "$flash_size" --flash-mode "$flash_mode" \
        "${flash_frequency_arguments[@]}" "$root/$name.elf" "$application"
    python3 tools/ci/validate_espressif_images.py "$application"
    echo "Firmware: $root/$name.elf"
    echo "Application image: $application"
    exit 0
fi

report="$root/$name-save-image.log"
if ! "$root/tools/espflash-$espflash_version/espflash" save-image --skip-update-check \
    --chip "$chip" --flash-size "$flash_size" --flash-mode "$flash_mode" \
    "${flash_frequency_arguments[@]}" \
    --partition-table "$partition_table" --partition-table-offset "$partition_table_offset" \
    "${bootloader_arguments[@]}" --merge "$root/$name.elf" "$root/$name-flash.bin" \
    > "$report" 2>&1; then
    cat "$report" >&2
    echo "Could not build the $board flash image with $partition_table." >&2
    exit 1
fi
cat "$report"

# Fail clearly when the firmware outgrows its partition, and warn before it does.
sizes=$(sed -n 's/^App\/part\. size: *\([0-9,]*\)\/\([0-9,]*\) bytes.*/\1 \2/p' "$report")
test -n "$sizes" || { echo "Could not read the firmware size from espflash." >&2; exit 1; }
read -r used capacity <<< "${sizes//,/}"
if (( used > capacity )); then
    echo "The $board firmware ($used bytes) does not fit in the application partition of $partition_table ($capacity bytes)." >&2
    exit 1
fi
if (( used * 3 > capacity * 2 )); then
    echo "Warning: the $board firmware uses $used of $capacity bytes; $partition_table should keep at least 50% headroom." >&2
fi
echo "Firmware: $root/$name.elf"
echo "Flash image: $root/$name-flash.bin"
