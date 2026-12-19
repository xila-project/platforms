# 0075. Verify firmware updates in the kernel against a pinned root key

- Status: Accepted
- Date: 2026-12-19
- Source: Recorded in [platforms#349](https://github.com/xila-project/platforms/issues/349)
- Crates: `xila-firmware-update-backend`, `xila-firmware-espressif`, `xila-board-wt32-sc01-plus`
- Review trigger: `package` stores verified `root.json` documents on the device, a root version floor is added (platforms#572), or a second board gets two firmware slots.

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
   text form of `root.pub`), takes the firmware keys of that `root.json`,
   verifies the manifest, and checks the board, the partition table digest,
   the security version (`XILA_FIRMWARE_SECURITY_VERSION`, 0 by default) and the
   image size. It reuses `TrustedRoot` and `xila-firmware-manifest` of
   package_manager, and has no parser of its own.
3. Only a verified header lets the backend erase and write the inactive slot.
   It hashes the image while it writes, then reads the slot back and hashes it
   again. `ACTIVATE` sets the slot as the next boot slot in the state `New`.
4. The firmware confirms itself when it mounts the device, after the kernel,
   the file systems and the drivers start, and before the startup
   application. A firmware that stops before that point is still on trial, and
   the bootloader starts the previous slot at the next boot.
5. The chip-independent part is the crate `xila-firmware-update-backend`
   (`firmware/update`), tested on the host with a memory slot. The Espressif
   part (`firmware/espressif/src/firmware_update.rs`) finds the inactive slot
   in the partition table and uses the `OtaUpdater` of
   `esp-bootloader-esp-idf` through the shared `esp_hal::flash::Flash`
   (decision 0074). It writes no update state format of its own.
6. The Cargo feature `firmware-update` of `xila-firmware-espressif` and of the
   board crate gates the code. The WT32-SC01 Plus enables it by default.
   Without `XILA_FIRMWARE_ROOT_PUBLIC_KEY`, the firmware still confirms itself
   but does not mount the device.
7. `firmware install ROOT SIGNATURE UPDATE`, a native executable of the
   firmware, sends the three files to the device. `package` does not drive
   firmware updates yet.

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
64 KiB), its signature and the 192-byte manifest, the objects of the JSON
parser, and a 3,072-byte partition table buffer while it changes the update
state. The heap peak is not measured on
the board.

## Limitations

- The backend keeps no minimum root version. An older `root.json` signed by
  the root key is accepted, with the firmware keys that it lists.
  platforms#572 tracks a version floor.
- The root key and the security version are fixed at build time. A new root
  key needs a new firmware.
- The confirmation checks only that the firmware reaches the device mount. It
  does not check the network or the graphical shell.

## Alternatives that were rejected

- Let `package` verify the update and send only the image. Rejected because
  the device would trust any program that can open the device (Core decision
  0332).
- Read a `root.json` that `package` stores. Rejected because `package` does not
  store it.
- Write the ESP-IDF update state entries with own code. Rejected because
  `esp-bootloader-esp-idf` has tested code for this format (decision 0074).

## References

- https://github.com/xila-project/platforms/issues/349.
- https://github.com/xila-project/platforms/issues/572.
- Decisions 0073 and 0074.
- Core decisions 0310 and 0332.
- `firmware/update/src/lib.rs`, `firmware/espressif/src/firmware_update.rs`.
