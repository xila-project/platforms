# 0074. Access the Espressif flash through `esp_hal::flash`

- Status: Accepted (supersedes the `esp-storage` pin of 0052)
- Date: 2026-12-19
- Source: Recorded in [platforms#438](https://github.com/xila-project/platforms/issues/438) and [platforms#349](https://github.com/xila-project/platforms/issues/349)
- Crates: `xila-firmware-espressif` and the Espressif boards
- Review trigger: a release of esp-hal makes `esp_hal::flash` stable or changes its RAM code, or a board starts the second core.

## Context

The Espressif firmware read, wrote and erased the storage partition through
`esp-storage` 0.11. That crate is deprecated in favour of `esp_hal::flash` and
the partition interface of `esp-bootloader-esp-idf` (esp-rs/esp-hal#6314).
The flash write path of `esp-storage` is in `.rwtext`, which the link check of
esp-hal 1.3 does not cover (decision 0052).

An over-the-air update (platforms#349) must also write the other firmware slot
and the ESP-IDF update state. The update API of `esp-bootloader-esp-idf`
(`OtaUpdater`) takes an `esp_hal::flash::Flash`. With `esp-storage`, the update
would need a second flash driver, or a hand-written copy of the update state
format.

## Decision

Remove `esp-storage`. `firmware/espressif/src/flash.rs` keeps one
`esp_hal::flash::Flash` for the board, created with the default configuration.
The storage partition reads and writes through it. A later change uses the
same instance for the update.

`esp_hal::flash` reads and writes 32-bit words from buffers in internal RAM.
The partition copies each transfer through a stack buffer of `CACHE_SIZE`
bytes, as it did with `esp-storage`. Write and erase are `unsafe`, because the
caller must not change flash that holds mapped code or data. The storage
partition holds neither.

The driver never unlocks the flash. `esp-storage` cleared the write protection
of the flash status register once before the first write; `esp_hal::flash`
has no such step. The driver relies on the second-stage bootloader, which
unlocks the flash when it starts.

The default `MultiCoreStrategy` is `AutoPark`. The second core does not run
Xila code on any board, so the operation does not park a core. `esp-storage`
returned an error in this case.

## Impact on the design priorities

Measured on 2026-12-19 from the linked ELF files with Rust 1.100.0 and
esp-hal 1.3.0. "Before" is Platforms `3f07686` (platforms#568), "after" is
this change on that base. Flash is the application image. Static RAM is `.data`
plus `.bss` on the ESP32 and the ESP32-S3. On the ESP32-P4, `size_report.py`
also counts the code in RAM as static RAM. The main stack is the `.stack` section, which receives the RAM
that remains. Code in RAM is `.rwtext.checked` plus `.rwtext`. All values are
bytes.

| Board | Flash before | Flash after | Static RAM before | Static RAM after | Main stack before | Main stack after | Code in RAM before | Code in RAM after |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| WT32-SC01 | 2,041,936 | 2,041,216 | 106,720 | 106,704 | 89,888 | 89,904 | 34,816 | 36,196 |
| WT32-SC01 Plus | 2,823,536 | 2,823,456 | 236,676 | 236,516 | 57,928 | 56,768 | 15,824 | 17,152 |
| ESP32-P4 Function EV Board | 598,240 | 599,840 | 282,632 | 284,936 | 167,860 | 165,556 | 7,120 | 9,584 |

The RAM code of the flash path grows by about 1,330 bytes on the ESP32 and the
ESP32-S3, and by about 2,460 bytes on the ESP32-P4. esp-hal builds at
`opt-level` 2 on these chips (decision 0052), and `esp-storage` built at "z".
On the
ESP32, instruction RAM is separate from data RAM, so the code in RAM does not
take space from the main stack. The main stack grows by 16 bytes because static
RAM is 16 bytes smaller. On the ESP32-S3, code in RAM and data share one memory, so the main
stack is 1,160 bytes smaller. On the ESP32-P4, `size_report.py` counts the
code in RAM as static RAM, so the main stack is 2,304 bytes smaller.

In return, the flash code that runs while the cache is off is in `.rwtext.checked`
(`with_caches_suspended`), so the linker rejects a reference from it to flash.
The update does not need a second flash driver or a copy of the ESP-IDF update
state format.

Every board stayed within the budgets of `tools/ci/size_budgets.toml` on that
base. Main has changed since then, for example with the I2S DMA ring. The board
builds of CI run `tools/ci/size_report.py report`, which fails the build when a
board exceeds a budget, so each new head is checked again.

Not measured: the write speed. This needs a board. The emulator boot tests of
CI format and mount the storage partition through the new path.

## Alternatives that were rejected

- Keep `esp-storage` until a release removes it. Rejected because the update
  then needs a second flash driver or a hand-written update state, and the
  write path stays outside the link check.
- Use `MultiCoreStrategy::Error`, as `esp-storage` did. Rejected because the
  strategy is a value that the RAM code reads at run time, so the park code
  stays in RAM anyway.

## Consequences

`esp_hal::flash` is an unstable API of esp-hal. An esp-hal update can change
it. The ELF check of platforms#439 must scan the RAM code of `esp_hal::flash`
instead of the RAM functions of `esp-storage`.

## References

- https://github.com/xila-project/platforms/issues/438.
- https://github.com/xila-project/platforms/issues/439.
- https://github.com/xila-project/platforms/issues/349.
- Decision 0052.
- `firmware/espressif/src/flash.rs`.
