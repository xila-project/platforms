# 0066. Release ADC1 after seeding the optional WT32 random source

- Status: Proposed
- Date: 2026-12-15
- Source: [Platforms issue 339](https://github.com/xila-project/platforms/issues/339)
- Review trigger: Board verification or a vendor driver for independent entropy.

## Decision

Keep the continuous SAR entropy source in the default firmware. Only the
experimental `analog-input` build borrows ADC1 during startup. Before the
radio starts, it enables the hardware entropy source, reads a 256-bit seed
through `Trng`, drops the reader and stops the source. Startup fails if
either operation fails. The converter then belongs to the analog input.

The random device uses the seeded ChaCha20 generator for the entire boot.
A critical section serializes reads of at most 32 bytes. The seed buffer
clears on drop. The generator state remains in internal memory. The device
does not restore entropy after a state compromise until the next boot.

## Alternatives and verification

The radio can sleep. Bootloader state alone cannot sustain random reads.
Espressif recommends a strong software generator seeded with hardware
entropy in this case. See the [ESP32 guide](https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-reference/system/random.html)
and the [ESP32-S3 guide](https://docs.espressif.com/projects/esp-idf/en/stable/esp32s3/api-reference/system/random.html).

Before changing defaults, verify startup and concurrent analog and random
reads on both boards with Wi-Fi off, during association and after disconnect.
Verify fresh seeds across cold and warm starts. Reconsider the policy if
continuous reseeding becomes necessary.
