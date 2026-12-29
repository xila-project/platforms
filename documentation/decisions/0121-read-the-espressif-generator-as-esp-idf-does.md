# 0121. Read the Espressif generator as ESP-IDF does

- Status: Accepted
- Date: 2026-12-29
- Source: Recorded (ESP-IDF v6.1.1, `components/esp_hw_support/hw_random.c`, and ESP-IDF v5.5, `components/bootloader_support/src/bootloader_random_esp32s3.c`)
- Crates: `xila-drivers-espressif`
- Review trigger: esp-hal waits as long as ESP-IDF on each chip ([esp-rs/esp-hal#5979](https://github.com/esp-rs/esp-hal/issues/5979)) and starts the noise source of the ESP32-S3 with the settings of ESP-IDF, or a new ESP-IDF release changes the numbers.

## Context

ESP-IDF waits between two 32-bit words of the hardware random number generator.
It counts cycles of the peripheral bus clock (APB), and the number depends on
the chip. During the wait, it reads the generator many times. It combines these
reads, the low-power timer and one last read with an exclusive OR. esp-hal 1.3.0
waits for 16 cycles on each chip and gives one read.
[Decision 0067](0067-esp32-p4-entropy.md) gave the ESP32-P4 an interval of 54
microseconds, from the comment in ESP-IDF v5.4.3. The code of ESP-IDF v6.1.1
waits for 56 microseconds.

## Decision

The driver reads the generator with the method of ESP-IDF v6.1.1, and waits for
at least the same time on each chip. One function in
`drivers/espressif/src/random/hardware.rs` contains the method, and one constant
contains the numbers. This record replaces the read interval of decision 0067.
The other parts of decision 0067 stay.

| Chip | Cycles in ESP-IDF | APB clock | Time in ESP-IDF | Interval of the driver |
|---|---|---|---|---|
| ESP32, ESP32-S2, ESP32-C3 | 16 | 80 MHz | 0.2 us | 2 us |
| ESP32-C2 | 16 | 40 MHz | 0.4 us | 2 us |
| ESP32-S3 | 1,778 | 80 MHz | 22.2 us | 24 us |
| ESP32-C6 | 2,560 | 40 MHz | 64 us | 65 us |
| ESP32-H2 | 1,536 | 32 MHz | 48 us | 49 us |
| ESP32-P4 | 5,600 | 100 MHz | 56 us | 57 us |

The driver measures the interval with the system timer, so it does not depend on
the frequency of the processor. The timer gives whole microseconds and rounds
down. For this reason, the driver rounds the time of ESP-IDF up and adds one
microsecond. All callers of the driver share the time of the last read. One
critical section contains the check of the interval, the last read and the new
time, so that two callers cannot use the same interval.

The driver uses the low-power timer on the ESP32-C6, the ESP32-H2 and the
ESP32-P4 only. It reads the timer one time for each word, not one time for each
byte. On the other chips, the timer needs 10 microseconds or more to give a new
value, and ESP-IDF does not wait for it.

### Settings of the noise source on the ESP32-S3

The generator also gets noise from the analog-to-digital converters. esp-hal
1.3.0 starts them, but three of its settings are not the settings of ESP-IDF
v5.5. The driver writes the values of ESP-IDF directly after the start. It stops
the timer of the converters before the change and starts it again after it.

| Setting | esp-hal 1.3.0 | ESP-IDF v5.5 and the driver |
|---|---|---|
| Interval between two conversions (`TIMER_TARGET`) | 3 | 70 |
| `ENT_RTC` (register 7 of the analog block 0x69) | 1 | 0 |
| `DTEST_RTC` (the same register) | 1 | 0 |

On the ESP32-C3, these settings are the same in esp-hal and in ESP-IDF v5.5.

## Impact on the design priorities

- RAM: the time of the last word takes 8 bytes.
- Processor time: a read waits in a loop. The table gives the time of the waits.
- The driver leaves the critical section between two checks of the interval.

| Chip | 32 bytes | 256 bytes | 4 KiB |
|---|---|---|---|
| ESP32, ESP32-S2, ESP32-C2, ESP32-C3 | 0.02 ms | 0.13 ms | 2.0 ms |
| ESP32-S3 | 0.19 ms | 1.5 ms | 25 ms |
| ESP32-H2 | 0.39 ms | 3.1 ms | 50 ms |
| ESP32-P4 | 0.46 ms | 3.6 ms | 58 ms |
| ESP32-C6 | 0.52 ms | 4.2 ms | 67 ms |

One read of the device gives 32 bytes at most. The virtual file system of Core
gives the other tasks a turn after 8 reads. Thus a long asynchronous read stops
the other tasks for the time of 256 bytes at most, not for the full read.

## Alternatives that were rejected

- A yield in the driver after each read. A synchronous caller makes one attempt
  and gets an error when the device is not ready. The virtual file system knows
  these callers, the driver does not.
- A wait in cycles of the processor, as in ESP-IDF. The time then depends on
  the frequency of the processor.
- Only the chips that need more than 16 cycles. This keeps two paths in the
  driver to save less than 2 microseconds for each word.

## Consequences

The interval is correct for the normal frequency of the peripheral bus clock.
No code in this repository changes this clock at run time. A change that does so
must also change the interval.

The driver does not support the ESP32-C5, the ESP32-C61 and the ESP32-S31.
ESP-IDF v6.1.1 waits for 16 cycles on these chips. A change that adds one of
them ([platforms#546](https://github.com/xila-project/platforms/issues/546))
checks its number again.

Code that uses the generator through esp-hal, for example the radio library,
does not use this wait.

## References

- [`hw_random.c` of ESP-IDF v6.1.1](https://github.com/espressif/esp-idf/blob/v6.1.1/components/esp_hw_support/hw_random.c)
- [`bootloader_random_esp32s3.c` of ESP-IDF v5.5](https://github.com/espressif/esp-idf/blob/v5.5/components/bootloader_support/src/bootloader_random_esp32s3.c)
- [Decision 0067](0067-esp32-p4-entropy.md)
