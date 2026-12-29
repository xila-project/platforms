# 0067. Reserve ADC1 for ESP32-P4 entropy by default

- Status: Accepted (read interval superseded by [0121](0121-read-the-espressif-generator-as-esp-idf-does.md))
- Date: 2026-12-18
- Source: Recorded in [platforms#410](https://github.com/xila-project/platforms/issues/410)
- Crates: `xila-drivers-espressif`, `xila-firmware-espressif`, `xila-board-esp32-p4-function-ev-board`
- Review trigger: esp-hal adds an ESP32-P4 read throttle or the seeded generator supports this chip.

## Context

The ESP32-P4 needs secure random bytes to create the first account on a fresh
file system. The continuous hardware entropy source and the GPIO 20 analog
input both need ADC1.

## Decision

Reserve ADC1 for the continuous source in the default firmware. Put the GPIO
20 analog input behind the `analog-input` Cargo feature. This feature assigns
ADC1 to GPIO 20 and leaves the random source unavailable.

On the ESP32-P4, allow at least 54 microseconds between register reads. ESP-IDF
reports tests at about 75 kHz for byte samples. Four byte periods per 32-bit
word give 53.33 microseconds, rounded up to 54. Allow one extra timer tick
because the clock rounds down to microseconds. Serialize each read with its
timestamp so that concurrent callers use the same interval.

## Impact on the design priorities

The default firmware omits GPIO 20 analog input code. One random device read
poll requests at most eight register words. The driver releases the critical
section between checks of the timer.

## Alternatives that were rejected

Keeping GPIO 20 enabled by default leaves first-account creation unavailable.
Waiting for the esp-hal throttle also leaves the default board without secure
random bytes.

## Consequences

The default firmware can mark a freshly formatted file system for
first-account creation. [Platforms #545](https://github.com/xila-project/platforms/issues/545)
tracks secure entropy for the optional analog input build.

## References

- [ESP-IDF v5.4.3 sampling rate](https://github.com/espressif/esp-idf/blob/v5.4.3/components/esp_hw_support/hw_random.c#L39-L41)
- [esp-rs/esp-hal#5979](https://github.com/esp-rs/esp-hal/issues/5979)
