# Espressif firmware

The board crates select the Cargo features for this shared firmware.

`network-settings` includes the Network tab when `graphics` includes Settings.
Enable it on boards that provide network interfaces. The WT32-SC01 Plus
enables it. The classic WT32-SC01 leaves it off.
