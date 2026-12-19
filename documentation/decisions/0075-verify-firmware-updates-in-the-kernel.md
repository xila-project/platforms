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
   hold the length of `root.json` and of its signature.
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
   partition. The security version floor is the higher of the stored floor and
   `XILA_FIRMWARE_SECURITY_VERSION` of the running firmware (0 by default).
   `ACTIVATE` records the versions of the authenticated manifest and
   `root.json` with the selected slot. The stored floors rise to them only
   after the new firmware confirms itself. A firmware that the bootloader
   rolls back raises nothing. The floors never use eFuses.
4. Only a verified header lets the backend write the inactive slot. Before the
   first erase, the backend makes the boot state select the running slot if
   it selects the inactive one. It then hashes the image while it writes,
   reads the slot back and hashes it again. A stream that fails or closes
   before a verified `FINISH` thus never starts. `ACTIVATE` selects the slot
   with the trial state `New`. After `ACTIVATE`, the backend refuses every new
   stream until the next start.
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
- Before the first erase of a slot, the module writes a new entry for the
  running slot in the state `Valid`, if the selected entry names the slot to
  erase.
- The floor record has two copies, one in each sector of `update-floors`. Each
  copy has a sequence number and a CRC-32. A write goes to the sector of the
  older copy, so a power loss keeps the newer copy.

## Impact on the design priorities

Measured on 2026-12-19 on the WT32-SC01 Plus application image, with Rust
1.100.0, on this change. The default features include `package-installer`,
which already links `TrustedRoot` and its JSON parser. The builds without
`package-installer` also leave out `package-slh-dsa-sha2-128s`. All values
are bytes.

| Features | Flash | Static RAM | Main stack | Code in RAM |
|---|---:|---:|---:|---:|
| Default, without `firmware-update` | 2,824,432 | 236,508 | 56,768 | 17,152 |
| Default, with `firmware-update` | 2,841,312 | 236,692 | 56,032 | 17,712 |
| Without `package-installer` and `firmware-update` | 2,583,840 | 235,592 | 57,696 | 17,152 |
| Without `package-installer`, with `firmware-update` | 2,601,712 | 235,776 | 56,944 | 17,712 |

The feature costs 16,880 bytes of flash with the package installer and 17,872
bytes without it. The JSON parsing and the root verification are included in
both numbers: the package installer shares only about 1,000 bytes of that
code. The feature costs 184 bytes of static RAM and 560 bytes of code in RAM,
so the main stack is 736 to 752 bytes smaller.

During an update, the backend allocates on the heap `root.json` (at most
64 KiB), its signature and the 192-byte manifest, and the objects of the JSON
parser. The heap peak is not measured on the board.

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
