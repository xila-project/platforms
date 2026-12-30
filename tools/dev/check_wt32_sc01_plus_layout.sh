#!/bin/sh
set -eu
# The flash tasks keep the storage partition: stop if the board has another
# storage partition, where the firmware would format the storage (decisions 0073 and 0117).
python3 tools/dev/espressif_layout_check.py --chip esp32s3 --port "$1" \
  --espflash "$2" \
  --layout examples/boards/wt32-sc01-plus/layout.toml --previous-storage 0x410000:0xBF0000
