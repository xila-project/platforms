# ESP32-P4X-Function-EV-Board

See the [build and flash instructions](../README.md#build-and-flash-the-esp32-p4-firmware).

The default firmware uses ADC1 to supply continuous entropy to
`/devices/random/source`. On blank storage, the first login creates the first
account. See [decision 0067](../../../documentation/decisions/0067-esp32-p4-entropy.md).

Enable `analog-input` to sample GPIO 20 on J1 pin 13 through
`/devices/adc/main`:

```sh
mise run build:esp32-p4-function-ev-board -- --features analog-input
```

This feature gives ADC1 to GPIO 20. Random reads and first-account creation
are unavailable in this build. [Platforms #545](https://github.com/xila-project/platforms/issues/545)
tracks secure entropy with analog input enabled.
