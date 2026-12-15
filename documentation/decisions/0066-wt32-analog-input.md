# 0066. Release ADC1 after seeding the optional WT32 random source

- Status: Proposed
- Date: 2026-12-15
- Source: [Platforms issue 339](https://github.com/xila-project/platforms/issues/339)
- Review trigger: Board verification or a vendor driver for independent entropy.

## Decision

Keep the continuous SAR entropy source in the default firmware. Only the
experimental `analog-input` build borrows ADC1 during startup. Before the
radio starts, it enables the hardware entropy source, reads the seed
through `Trng`, drops the reader and stops the source. Startup fails if
either operation fails. The converter then belongs to the analog input.

The device holds only a 32-byte ChaCha20 key. The startup seed is 96 bytes.
Startup reads it in three chunks of 32 bytes and folds each chunk into
the key. Every chunk, every key copy and every output block is cleared on
drop.

Each block of at most 32 bytes does the following:

1. Read 32 bytes from the hardware random register through `Rng`, outside
   the lock.
2. Under a critical section, XOR them into the key and compute one ChaCha20
   block with a fixed counter and nonce.
3. Use the first 32 bytes of the block as the new key. Release the next bytes
   as output.

The old key does not survive the call (fast key erasure). A later
compromise of the key does not reveal earlier output (backward protection).
The register input reseeds the key on every request while Wi-Fi runs.
The critical section covers one block only. A longer request runs the
steps again for each block. It does not refill a buffer under the lock.

The code reads the register through `Rng`, not `Trng`. A `Trng` reader needs
the entropy source. esp-radio can turn the source off, and a later `Trng` read
then panics in esp-hal. A `Rng` read does not panic.

While the source is off, the register is not a verified entropy source. The
mixed input then adds no assured entropy. The 96 seed bytes carry the
security of the generator. The key chain keeps the output unpredictable
to anyone who does not know the key.

## Code outside the generator

The generator does not cover every use of the register. esp-radio reads the
register directly for its own needs. That code bypasses this device and
its key. Any other code that reads the register directly bypasses it too.

## Alternatives and verification

The radio can sleep. Bootloader state alone cannot sustain random reads.
Espressif recommends a strong software generator seeded with hardware
entropy in this case. See the [ESP32 guide](https://docs.espressif.com/projects/esp-idf/en/stable/esp32/api-reference/system/random.html)
and the [ESP32-S3 guide](https://docs.espressif.com/projects/esp-idf/en/stable/esp32s3/api-reference/system/random.html).

Before changing defaults, verify startup and concurrent analog and random
reads on both boards with Wi-Fi off, during association and after disconnect.
Verify fresh seeds across 20 cold and 20 warm starts (procedure in
[issue 339](https://github.com/xila-project/platforms/issues/339)). Reconsider the policy if the
register input proves too weak after the source stops.
