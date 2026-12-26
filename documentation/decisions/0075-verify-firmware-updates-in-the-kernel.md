# 0075. Verify firmware updates in the kernel against a pinned root key

- Status: Accepted
- Date: 2026-12-19
- Source: Recorded in [platforms#349](https://github.com/xila-project/platforms/issues/349)
- Crates: `xila-firmware-update-backend`, `xila-firmware-espressif`, `xila-board-wt32-sc01-plus`
- Review trigger: `package` stores verified `root.json` documents on the device, a policy floor is added (platforms#572), or a second board gets two firmware slots.

## Context

The WT32-SC01 Plus has two 6 MiB firmware slots and the ESP-IDF bootloader
with rollback (decision 0073). Core defines the firmware update interface:
the `FirmwareBackend` trait and the `/devices/system/firmware` device
(`xila-firmware-update`). The caller of that device supplies no trust key and
no slot (Core decision 0332).

package_manager defines the signed firmware manifest (`xila-firmware-manifest`)
and the firmware keys of `root.json` (`TrustedRoot::firmware_keys`). A firmware
key signs the manifest. The manifest binds the board, the SHA-256 of the
partition table, the security version and the SHA-256 of the image.

The `package` executable of Applications keeps the root key, the root version
and the policy floor of each repository. It does not keep `root.json`. The
firmware thus has no stored, verified `root.json` to read.

## Decision

The kernel verifies everything. The program that sends the update only
transfers bytes.

1. The stream to `/devices/system/firmware` is `root.json`, its signature, the
   signed manifest (192 bytes) and the image. The 8 bytes of `BEGIN` metadata
   hold the length of `root.json` and of its signature. A stream can also end
   after the signature ([decision 0099](0099-raise-the-root-floor-without-an-update.md)).
2. The backend keeps the first three parts in memory. It verifies `root.json`
   with the root key pinned at build time (`XILA_FIRMWARE_ROOT_PUBLIC_KEY`, the
   text form of `root.pub`) and takes the firmware keys of that `root.json`
   only. The root of another repository never gives firmware keys. The backend
   verifies the manifest, and checks the board, the partition table digest,
   the floors (item 3) and the image size. It reuses `TrustedRoot` and
   `xila-firmware-manifest` of package_manager, and has no parser of its own.
3. Two floors stop a rollback to an older firmware or an older `root.json`:
   the lowest security version of the manifest and the lowest version of
   `root.json`. The board stores them in flash, in the `update-floors`
   partition. Each floor is the higher of the stored floor and the floor that
   the running firmware was built with. The board gives both build floors to
   the backend. `XILA_FIRMWARE_SECURITY_VERSION` sets the build security
   version floor (0 by default).
   `ACTIVATE` records the versions of the authenticated manifest and
   `root.json` with the selected slot. The stored floors rise to them only
   after the new firmware confirms itself. A firmware that the bootloader
   rolls back raises nothing. The floors never use eFuses. A stream without an
   update raises the root floor at `FINISH` (decision 0099).
4. Only a verified header lets the backend write the inactive slot. Before the
   first erase, the backend makes the boot state select the running slot if it
   selects the inactive one. It then hashes the image while it writes, reads
   the slot back and hashes it again. The boot state thus never selects a
   stream that fails or closes before a verified `FINISH`. The ESP-IDF
   bootloader still tries the other slot when the selected image does not
   load. So once a stream has erased part of the slot, a failed write, a
   refused image or an abort before `ACTIVATE` makes the backend erase the
   first sector of the slot (platforms#594). An abort before the first erase
   keeps the previous firmware. An image that a power loss interrupts stays in
   the slot until the next stream. If the erase fails, `ABORT` returns the
   error, and the program that holds the device can send `ABORT` again. If
   that program closes the device, each open fails until the next start. The
   image then stays until a new stream writes the slot. `ACTIVATE` selects
   the slot with the trial state `New`. After `ACTIVATE`, the backend refuses
   every new stream until the next start.
5. The firmware confirms itself after the kernel, the file systems and the
   drivers start, and before the startup application. Only then does it mount
   the device. A firmware that stops before that point is still on trial, and
   the bootloader starts the previous slot at the next boot. A firmware that
   cannot confirm itself does not mount the device, so it cannot erase the
   slot that it would roll back to.
6. The chip-independent part is the crate `xila-firmware-update-backend`
   (`firmware/update`), tested on the host with a memory slot. Its `esp_idf`
   module writes the ESP-IDF boot state and the floors. The Espressif part
   (`firmware/espressif/src/firmware_update.rs`) finds the partitions in the
   partition table and gives the module the shared `esp_hal::flash::Flash`
   (decision 0074).
7. The Cargo feature `firmware-update` of `xila-firmware-espressif` and of the
   board crate gates the code. The WT32-SC01 Plus enables it by default. The
   build fails if `XILA_FIRMWARE_ROOT_PUBLIC_KEY` or
   `XILA_FIRMWARE_SECURITY_VERSION` has an invalid value. Without
   `XILA_FIRMWARE_ROOT_PUBLIC_KEY`, the firmware still confirms itself but
   does not mount the device.
8. `firmware install ROOT SIGNATURE UPDATE`, a native executable of the
   firmware, opens the device first, so only root can send an update. It reads
   at most 64 KiB of `root.json` and at most the largest signature, and it
   streams the update file in chunks. `package` does not drive firmware
   updates yet.

### Order of the flash writes

The ESP-IDF boot state has two 32-byte entries, one in each sector of the
`ota` data partition. Each entry holds a sequence number, a state and a CRC-32
of the sequence number. The bootloader starts the slot of the entry with the
highest sequence number that has a correct CRC-32 and that is not `Invalid` or
`Aborted`. The `esp_idf` module writes each entry with one sector erase and
one 32-byte write, in this order:

- `ACTIVATE` first writes the floor record with the versions of the update.
  It then writes the new entry, with the next sequence number and the state
  `New`, into the sector that does not hold the selected entry. A power loss
  during this write leaves an entry with a wrong CRC-32, so the bootloader
  starts the running slot. The selection and the trial state change in the
  same write.
- The confirmation writes `Valid` into the sector of the selected entry, as
  ESP-IDF does. A power loss after the erase leaves only the previous entry,
  so the bootloader starts the previous firmware. Then the module raises the
  floors.
- Before the first erase of a slot, the module first rewrites the floor
  record without the recorded update, if that update names the slot to erase.
  It then writes a new entry for the running slot in the state `Valid`, if the
  selected entry does not name the running slot. This includes a boot state
  with no selected entry.
- The floor record has two copies, one in each sector of `update-floors`. Each
  copy has a sequence number and a CRC-32. A write goes to the sector of the
  older copy, so a power loss keeps the newer copy.

## Impact on the design priorities

Measured on 2026-12-19 on the WT32-SC01 Plus application image, with Rust
1.100.0, at the top of this pull request stack rebased on `main` (`29dd2a70`,
Core `68d6d0f3`), with package_manager#152 and #153 at `fd4d2657` and
`6a2d60ef`. The image with the feature has a test root key in
`XILA_FIRMWARE_ROOT_PUBLIC_KEY`. `mise run build:wt32-sc01-plus-application`,
then `mise -E ci run ci:size-report wt32-sc01-plus`. All values are bytes.

| Features | Image | Static RAM |
|---|---:|---:|
| Default, with `firmware-update` | 2,842,096 | 236,584 |
| Default without `firmware-update` | 2,813,360 | 236,424 |

The feature costs 28,736 bytes of flash and 160 bytes of static RAM. The
default features include `package-installer`, which already links
`TrustedRoot` and its JSON parser. The first measurement of 2026-12-19, before
the `esp_idf` module, the update floors and the partition discovery, gave
16,880 bytes of flash and 184 bytes of static RAM.

During an update, the backend allocates on the heap `root.json` (at most
64 KiB), its signature (at most the signature size of the pinned root key, 65
bytes for Ed25519, platforms#595), the 192-byte manifest and the objects of
the JSON parser, and frees them after the header check. The heap peak of the backend
and of `firmware_update::Update`, measured on `i686-unknown-linux-gnu` (the
same 32-bit pointers as Xtensa) with a counting allocator over one complete
stream and `ACTIVATE`:

| `root.json` | Heap peak |
|---|---:|
| 535 bytes, one key in each role | 1,673 |
| 1,375 bytes, four keys in each role | 3,119 |

`firmware install` adds its own buffers: `root.json` and its signature, read
in 256-byte steps into vectors that can reserve up to twice their length, and
a 4,096-byte buffer for the update file. With the 535-byte `root.json`, the
total is about 7 KiB. The peak on the board, with the allocator of the
firmware, is not measured.

## Limitations

- The backend keeps no policy floor of `root.json` (the lowest accepted
  signature suites). platforms#572 tracks it.
- The root key and the build security version are fixed at build time. A new
  root key needs a new firmware.
- The confirmation checks only that the firmware reaches the device mount. It
  does not check the network or the graphical shell.
- The order of the flash writes assumes that a 32-byte flash write programs
  its bytes in order, so that the CRC-32 is the last part of an entry to
  change.
- When both copies of the floor record are damaged, the device reads no stored
  floor: only the build floors apply, and `EspIdfSlot` logs an error once per
  start. Two fully erased sectors look like a fresh partition and log nothing.
  A power loss alone cannot damage both copies.
- An interrupted erase of the sector of an `Aborted` entry can change its state
  word and keep its sequence number and CRC-32. The bootloader then starts the
  new, verified image without a trial boot. ESP-IDF has the same exposure.
  platforms#587 tracks a fix.
- A device accepts an update signed by a revoked firmware key until it
  receives the newer `root.json`. [Decision 0099](0099-raise-the-root-floor-without-an-update.md)
  accepts it without an update. platforms#585 tracks the program that sends
  it.
- When the erase of the first sector of an image that was not activated
  fails, the boot state does not select the image (platforms#594). If the
  erase fails, `ABORT` returns the error, and the program that holds the
  device can send `ABORT` again. If that program closes the device, each open
  fails until the next start. The image then stays until a new stream writes
  the slot.
- The floors are in a flash partition that the running firmware can write. A
  person with physical access can erase them with a flash tool. Secure Boot and
  flash encryption are out of scope here.

## Alternatives that were rejected

- Let `package` verify the update and send only the image. Rejected because
  the device would trust any program that can open the device (Core decision
  0332).
- Read a `root.json` that `package` stores. Rejected because `package` does not
  store it.
- Use the `OtaUpdater` of `esp-bootloader-esp-idf` 0.7 for the boot state.
  Rejected because it selects a slot and sets the trial state in two writes:
  a power loss between them selects the slot without a trial. It also refuses
  the whole boot state when one entry has a wrong CRC-32, which a power loss
  causes, and it reads the 3,072-byte partition table on the heap for each
  change.
- Store the floors in eFuses. Rejected because eFuses cannot be erased: a
  mistake in a release would block the board.
- Store the floors in the free bytes of the `ota` data sectors. Rejected
  because the bootloader erases these sectors when it changes the trial
  state.

## References

- https://github.com/xila-project/platforms/issues/349.
- https://github.com/xila-project/platforms/issues/572.
- Decisions 0073 and 0074.
- Core decisions 0310 and 0332.
- `firmware/update/src/lib.rs`, `firmware/espressif/src/firmware_update.rs`.
