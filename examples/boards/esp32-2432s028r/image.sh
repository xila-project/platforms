# The image settings of this board. tools/dev/build_espressif_image.sh reads this file.
# shellcheck shell=bash disable=SC2034
chip=esp32
target=xtensa-esp32-none-elf
flash_mode=dio
flash_size=4mb
# The module can have an ESP32 of revision v1.0, older than esp-hal's default
# minimum (v3.0).
export ESP_HAL_CONFIG_MIN_CHIP_REVISION=100
# RAM is the first design priority and this board has no PSRAM, so keep the
# switch tables and the merged constants in flash (platforms#359).
export ESP_HAL_CONFIG_PLACE_SWITCH_TABLES_IN_RAM=false
# The same rule as in the Rust code (.cargo/config.toml): no S32C1I instruction,
# which the atomics check of the build script verifies.
c_flags="-mdisable-hardware-atomics"
