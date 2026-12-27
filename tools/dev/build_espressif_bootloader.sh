#!/usr/bin/env bash
# Builds the ESP-IDF second-stage bootloader of each board that has a
# examples/boards/BOARD/bootloader/sdkconfig.defaults, with a pinned ESP-IDF
# release (decisions 0073, 0110 and 0116).
#
#   tools/dev/build_espressif_bootloader.sh ESP_IDF_VERSION ESP_IDF_COMMIT check|update [BOARD...]
#
# `check` builds the bootloaders and fails when one differs from the committed
# examples/boards/BOARD/bootloader.bin. `update` replaces the committed files.
# After an update, put the new SHA-256 into the manifests of the board. Without
# BOARD, the script builds all of them. The build outputs stay in
# target/espressif-bootloader/BOARD/build/bootloader/bootloader.bin.
#
# The script clones ESP-IDF ESP_IDF_VERSION into
# target/espressif-bootloader/esp-idf-ESP_IDF_VERSION and checks that the tag is
# ESP_IDF_COMMIT. The ESP-IDF tool installer then puts the GCC versions of that
# release and its Python environment into target/espressif-bootloader/tools.
# Set ESP_IDF_DIRECTORY to use another checkout of the same commit, and
# IDF_TOOLS_PATH to keep the tools in another directory.
#
# The partition table of the build comes from the nanoflash layout of the
# board, so the bootloader configuration holds no copy of it.
set -euo pipefail

if (( $# < 3 )); then
    echo "Usage: $0 ESP_IDF_VERSION ESP_IDF_COMMIT check|update [BOARD...]" >&2
    exit 2
fi

version=$1
commit=$2
mode=$3
shift 3
case "$mode" in
    check | update) ;;
    *) echo "Unknown mode: $mode (expected check or update)" >&2; exit 2 ;;
esac
boards=("$@")
if (( ${#boards[@]} == 0 )); then
    for configuration in "$PWD"/examples/boards/*/bootloader/sdkconfig.defaults; do
        boards+=("$(basename "${configuration%/bootloader/sdkconfig.defaults}")")
    done
fi
for board in "${boards[@]}"; do
    test -f "examples/boards/$board/bootloader/sdkconfig.defaults" || { echo "$board has no ESP-IDF bootloader configuration" >&2; exit 2; }
    test -f "examples/boards/$board/layout.toml" || { echo "$board has no layout.toml" >&2; exit 2; }
done

root="$PWD/target/espressif-bootloader"
idf="${ESP_IDF_DIRECTORY:-$root/esp-idf-$version}"
mkdir -p "$root"
if [[ ! -d $idf/.git ]]; then
    git clone --quiet --depth 1 --branch "$version" --recurse-submodules --shallow-submodules \
        https://github.com/espressif/esp-idf.git "$idf"
fi
actual=$(git -C "$idf" rev-parse HEAD)
if [[ $actual != "$commit" ]]; then
    echo "ESP-IDF in $idf is $actual, expected $commit ($version)." >&2
    exit 1
fi

export IDF_PATH="$idf"
export IDF_TOOLS_PATH="${IDF_TOOLS_PATH:-$root/tools}"
export IDF_PYTHON_ENV_PATH="$IDF_TOOLS_PATH/python_env/esp-idf-$version"
export IDF_COMPONENT_MANAGER=0

# Build one board. Each call runs in its own subshell, so a tool path does not
# reach the next board.
build() (
    set -e
    board=$1
    directory="$PWD/examples/boards/$board"
    configuration="$directory/bootloader/sdkconfig.defaults"
    case $(sed -n 's/^CONFIG_IDF_TARGET="\(.*\)"$/\1/p' "$configuration") in
        esp32 | esp32s2 | esp32s3) gcc=xtensa-esp-elf ;;
        esp32c* | esp32h* | esp32p4) gcc=riscv32-esp-elf ;;
        *) echo "$configuration names no known CONFIG_IDF_TARGET." >&2; exit 2 ;;
    esac
    # Install only the GCC that this release recommends for the chip and the
    # Python environment of the release. `idf_tools.py export` refuses to run
    # without the other tools of the release, so set PATH here.
    python3 "$idf/tools/idf_tools.py" --non-interactive install "$gcc"
    if ! "$IDF_PYTHON_ENV_PATH/bin/python" "$idf/tools/idf_tools.py" check-python-dependencies \
        > /dev/null 2>&1; then
        # idf_tools.py fails when IDF_PYTHON_ENV_PATH does not exist yet.
        mkdir -p "$IDF_PYTHON_ENV_PATH"
        python3 "$idf/tools/idf_tools.py" --non-interactive install-python-env
    fi
    gcc_version=$(python3 -c '
import json, sys
tools = json.load(open(sys.argv[1]))["tools"]
tool = next(tool for tool in tools if tool["name"] == sys.argv[2])
print(next(item["name"] for item in tool["versions"] if item["status"] == "recommended"))' \
        "$idf/tools/tools.json" "$gcc")
    export PATH="$IDF_TOOLS_PATH/tools/$gcc/$gcc_version/$gcc/bin:$IDF_PYTHON_ENV_PATH/bin:$PATH"

    work="$root/$board"
    rm -rf -- "$work"
    mkdir -p "$work"
    cp -R tools/dev/espressif_bootloader "$work/project"
    cp "$configuration" "$work/project/"
    nanoflash layout write "$directory/layout.toml" --format espressif \
        --output "$work/partition-table.bin"
    "$IDF_PYTHON_ENV_PATH/bin/python" "$idf/components/partition_table/gen_esp32part.py" --quiet \
        "$work/partition-table.bin" "$work/project/partitions.csv"
    offset=$(nanoflash layout check "$directory/layout.toml" --json | python3 -c '
import json, sys
partitions = json.load(sys.stdin)["report"]["partitions"]
print(next(hex(p["offset"]) for p in partitions if p["role"] == "partition-table"))')
    grep -qx "CONFIG_PARTITION_TABLE_OFFSET=$offset" "$configuration" || {
        echo "CONFIG_PARTITION_TABLE_OFFSET in $configuration is not $offset, the offset of layout.toml." >&2
        exit 1
    }

    (cd "$work/project" && "$IDF_PYTHON_ENV_PATH/bin/python" "$idf/tools/idf.py" -B "$work/build" bootloader)
    output="$work/build/bootloader/bootloader.bin"
    sha256sum "$output"

    if [[ $mode == update ]]; then
        cp "$output" "$directory/bootloader.bin"
        echo "Updated $directory/bootloader.bin. Put its SHA-256 into the manifests of $board."
    elif ! cmp --silent "$output" "$directory/bootloader.bin"; then
        echo "The bootloader built from $version differs from $directory/bootloader.bin." >&2
        exit 1
    else
        echo "$directory/bootloader.bin matches the build from $version."
    fi
)

# Build each board also after a difference, so one run shows all of them. A
# subshell in a list runs without `set -e`, so start it on its own.
failed=()
for board in "${boards[@]}"; do
    set +e
    build "$board"
    status=$?
    set -e
    (( status == 0 )) || failed+=("$board")
done
if (( ${#failed[@]} )); then
    echo "Failed: ${failed[*]}" >&2
    exit 1
fi
