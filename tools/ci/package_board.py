"""Prepare and validate the files for a board release without a device."""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib

from validate_espressif_images import validate_image


BOARD_DIRECTORIES = {
    "nano-33-ble": Path("examples/nano_33_ble"),
    "esp32-c3-generic": Path("examples/boards/esp32-c3-generic"),
    "esp32-c6-generic": Path("examples/boards/esp32-c6-generic"),
    "esp32-generic": Path("examples/boards/esp32-generic"),
    "esp32-s3-generic": Path("examples/boards/esp32-s3-generic"),
    "wt32-sc01": Path("examples/boards/wt32-sc01"),
    "wt32-sc01-plus": Path("examples/boards/wt32-sc01-plus"),
}
# Flash mode and flash size/frequency bytes from the board flash settings.
# The ROM loads an ESP-IDF bootloader in DIO: a QIO bootloader keeps DIO in its
# header and switches the flash chip to quad I/O itself.
# The generic boards use DIO at 40 MHz (`0x20`) with a 4 MiB flash chip; the
# ESP32-C6 and ESP32-C3 ROM accept the same bytes.
ESPRESSIF_HEADERS = {
    "esp32-c3-generic": {"bootloader": (0x02, 0x20), "firmware": (0x02, 0x20)},
    "esp32-c6-generic": {"bootloader": (0x02, 0x20), "firmware": (0x02, 0x20)},
    "esp32-generic": {"bootloader": (0x02, 0x20), "firmware": (0x02, 0x20)},
    "esp32-s3-generic": {"bootloader": (0x02, 0x20), "firmware": (0x02, 0x20)},
    "wt32-sc01": {"bootloader": (0x02, 0x20), "firmware": (0x02, 0x20)},
    "wt32-sc01-plus": {"bootloader": (0x02, 0x4F), "firmware": (0x00, 0x4F)},
}


def stage_image(source, destination, expected_header=None):
    shutil.copyfile(source, destination)
    if expected_header is not None:
        validate_image(destination)
    with destination.open("rb") as stream:
        if expected_header is not None and tuple(stream.read(4)[2:4]) != expected_header:
            raise ValueError(f"{source}: incorrect ESP flash mode, size or frequency")
        stream.seek(0)
        digest = hashlib.file_digest(stream, "sha256").hexdigest()
    return {"path": destination.name, "sha256": digest}


def write_manifest(path, board):
    path.write_text(json.dumps({"board": [board]}, indent=2) + "\n")


def package_board(board_name):
    directory = BOARD_DIRECTORIES[board_name]
    source_board = tomllib.loads((directory / "manifest.toml").read_text())["board"][0]
    source_images = {image["partition"]: image for image in source_board.pop("image")}
    # The application partition: `firmware`, or the first slot of a board with
    # two firmware slots (`firmware-a`, decision 0073).
    firmware_partition = next(
        name for name in source_images if name not in ("bootloader", "storage")
    )
    layout = directory / source_board["layout"]
    report = json.loads(subprocess.check_output(
        ["nanoflash", "layout", "check", str(layout), "--json"],
        text=True,
    ))["report"]
    partitions = {partition["name"]: partition for partition in report["partitions"]}
    storage_name = "seed.img" if board_name == "nano-33-ble" else "storage.img"
    storage = Path("target/seed") / board_name / storage_name
    if storage.stat().st_size != partitions["storage"]["size"]:
        raise ValueError(f"{storage}: size differs from the storage partition")

    output = Path("target/board-release") / board_name
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as temporary:
        staging = Path(temporary)
        files = staging / "assets"
        files.mkdir()
        layout_asset = files / f"{board_name}-layout.toml"
        shutil.copyfile(layout, layout_asset)
        headers = ESPRESSIF_HEADERS.get(board_name, {})
        firmware_source = directory / source_images[firmware_partition]["path"]
        if firmware_source.stat().st_size == 0:
            raise ValueError(f"{firmware_source}: firmware image is empty")
        firmware = stage_image(
            firmware_source, files / f"{board_name}.bin", headers.get("firmware"),
        )
        storage_image = stage_image(storage, files / f"{board_name}-storage.img")
        images = []
        if "bootloader" in source_images:
            source = source_images["bootloader"]
            bootloader = stage_image(
                directory / source["path"], files / f"{board_name}-bootloader.bin",
                headers["bootloader"],
            )
            if bootloader["sha256"] != source["sha256"]:
                raise ValueError(f"{board_name}: bootloader digest differs from the board manifest")
            images.append({"partition": "bootloader", **bootloader})
        full = files / f"{board_name}-install.json"
        write_manifest(full, source_board | {
            "layout": layout_asset.name,
            "image": images + [
                {"partition": firmware_partition, **firmware},
                {"partition": "storage", **storage_image},
            ],
        })

        # A layout makes nanoflash generate an Espressif partition table.
        # An update writes at the existing firmware offset and keeps that table,
        # so the erased partitions become offsets too.
        update = files / f"{board_name}-update.json"
        if source_board["protocol"] == "espressif":
            source_board.pop("layout")
            placement = {"offset": partitions[firmware_partition]["offset"]}
            source_board["erase"] = [
                {"offset": partitions[entry["partition"]]["offset"],
                 "size": partitions[entry["partition"]]["size"]}
                if "partition" in entry else entry
                for entry in source_board.get("erase", [])
            ]
            if not source_board["erase"]:
                source_board.pop("erase")
        else:
            source_board["layout"] = layout_asset.name
            placement = {"partition": firmware_partition}
        write_manifest(update, source_board | {"image": [placement | firmware]})

        # nanoflash checks the image sizes against the full layout and checks
        # the digests in both manifests. No serial port is needed.
        for manifest in (full, update):
            subprocess.run(
                ["nanoflash", "image", "build", "--board", str(manifest),
                 "--output", str(staging / "validation.bin")],
                check=True,
            )
        shutil.copytree(files, output, dirs_exist_ok=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("board", choices=BOARD_DIRECTORIES)
    try:
        package_board(parser.parse_args().board)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(str(error)) from error


if __name__ == "__main__":
    main()
