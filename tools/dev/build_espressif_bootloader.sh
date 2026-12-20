#!/usr/bin/env bash
# Builds the ESP-IDF second-stage bootloader of a board from the project in
# examples/boards/BOARD/bootloader, with a pinned ESP-IDF release (decision 0073).
#
#   tools/dev/build_espressif_bootloader.sh ESP_IDF_VERSION ESP_IDF_COMMIT BOARD [check|update]
#
# `check` (the default) builds the bootloader and fails when it differs from the
# committed examples/boards/BOARD/bootloader.bin. `update` replaces the
# committed file. After an update, put the new SHA-256 into the manifests of the
# board.
#
# The script clones ESP-IDF ESP_IDF_VERSION into
# target/espressif-bootloader/esp-idf-ESP_IDF_VERSION and checks that the tag is
# ESP_IDF_COMMIT. The ESP-IDF tool installer then puts the GCC version of that
# release and its Python environment into target/espressif-bootloader/tools.
# Set ESP_IDF_DIRECTORY to use another checkout of the same commit, and
# IDF_TOOLS_PATH to keep the tools in another directory.
#
# The partition table of the build comes from the nanoflash layout of the
# board, so the bootloader project holds no copy of it.
set -euo pipefail

if (( $# < 3 )); then
    echo "Usage: $0 ESP_IDF_VERSION ESP_IDF_COMMIT BOARD [check|update]" >&2
    exit 2
fi

version=$1
commit=$2
board=$3
mode=${4:-check}
case "$mode" in
    check | update) ;;
    *) echo "Unknown mode: $mode (expected check or update)" >&2; exit 2 ;;
esac

directory="$PWD/examples/boards/$board"
project="$directory/bootloader"
test -f "$project/sdkconfig.defaults" || { echo "$board has no ESP-IDF bootloader project" >&2; exit 2; }
test -f "$directory/layout.toml" || { echo "$board has no layout.toml" >&2; exit 2; }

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
# Install only the Xtensa GCC that this release recommends and the Python
# environment of the release. `idf_tools.py export` refuses to run without the
# other tools of the release, so set PATH here.
python3 "$idf/tools/idf_tools.py" --non-interactive install xtensa-esp-elf
if ! "$IDF_PYTHON_ENV_PATH/bin/python" "$idf/tools/idf_tools.py" check-python-dependencies \
    > /dev/null 2>&1; then
    # idf_tools.py fails when IDF_PYTHON_ENV_PATH does not exist yet.
    mkdir -p "$IDF_PYTHON_ENV_PATH"
    python3 "$idf/tools/idf_tools.py" --non-interactive install-python-env
fi
gcc_version=$(python3 -c '
import json, sys
tools = json.load(open(sys.argv[1]))["tools"]
tool = next(tool for tool in tools if tool["name"] == "xtensa-esp-elf")
print(next(item["name"] for item in tool["versions"] if item["status"] == "recommended"))' \
    "$idf/tools/tools.json")
export PATH="$IDF_TOOLS_PATH/tools/xtensa-esp-elf/$gcc_version/xtensa-esp-elf/bin:$IDF_PYTHON_ENV_PATH/bin:$PATH"

work="$root/$board"
rm -rf -- "$work"
mkdir -p "$work"
cp -R "$project" "$work/project"
nanoflash layout write "$directory/layout.toml" --format espressif \
    --output "$work/partition-table.bin"
"$IDF_PYTHON_ENV_PATH/bin/python" "$idf/components/partition_table/gen_esp32part.py" --quiet \
    "$work/partition-table.bin" "$work/project/partitions.csv"
offset=$(nanoflash layout check "$directory/layout.toml" --json | python3 -c '
import json, sys
partitions = json.load(sys.stdin)["report"]["partitions"]
print(next(hex(p["offset"]) for p in partitions if p["role"] == "partition-table"))')
grep -qx "CONFIG_PARTITION_TABLE_OFFSET=$offset" "$project/sdkconfig.defaults" || {
    echo "CONFIG_PARTITION_TABLE_OFFSET in $project/sdkconfig.defaults is not $offset, the offset of layout.toml." >&2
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
