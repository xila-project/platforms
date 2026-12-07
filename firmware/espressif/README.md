# Espressif firmware

The board crates select the Cargo features for this shared firmware.

`network-settings` includes the Network tab when `graphics` includes Settings.
Enable it on boards that provide network interfaces. The WT32-SC01 Plus
enables it. The classic WT32-SC01 leaves it off.

`storage-format` includes the native `format` command. It can format a block
device that the firmware registers. The WT32-SC01 Plus enables it for its
microSD card.

`watchdog` enables the executor supervisor and mounts the read-only
`/devices/watchdog` status node. Each board crate enables `watchdog` by default
and selects its timeout. Use `--no-default-features` on the board crate and
select any other features you need to omit the watchdog.

## Design decisions

- [0040. Task and executor activity metrics in native and embedded examples](../../documentation/decisions/0040-executor-activity-metrics.md)
- [0042. Use a hardware watchdog on each embedded board](../../documentation/decisions/0042-watchdogs-on-embedded-boards.md)
