# Espressif firmware

The board crates select the Cargo features for this shared firmware.

`network-settings` includes the Network tab when `graphics` includes Settings.
Enable it on boards that provide network interfaces. The WT32-SC01 Plus
enables it. The classic WT32-SC01 leaves it off.

`storage-format` includes the native `format` command. It can format a block
device that the firmware registers. The WT32-SC01 Plus enables it for its
microSD card.

`speaker` mounts PCM playback over I2S at `/devices/audio/playback`. It needs
an ESP32-S3. The WT32-SC01 Plus enables it through its default `speaker`
feature.

## Design decisions

- [0040. Task and executor activity metrics in native and embedded examples](../../documentation/decisions/0040-executor-activity-metrics.md)
