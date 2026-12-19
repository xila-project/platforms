# Firmware update backend

`xila-firmware-update-backend` implements the `FirmwareBackend` trait of Core
(`xila-firmware-update`) for boards with two firmware slots. It does not
depend on a chip. A board gives it the inactive slot and the boot state
through the `Slot` trait.

The stream that a program writes to `/devices/system/firmware` holds:

1. `root.json` of the repository;
2. the signature of `root.json`;
3. the signed firmware manifest (192 bytes);
4. the firmware image.

The `BEGIN` metadata holds the length of `root.json` and the length of its
signature, as two 32-bit little-endian integers.

The backend verifies `root.json` with the root key pinned in the firmware,
the manifest with a firmware key of that `root.json`, and the board, the
partition table digest, the security version and the image size. A rejected
header never erases or writes the slot. The backend then writes the image,
hashes it, reads the slot back and hashes it again before `ACTIVATE` can make
it the next boot slot.

The Cargo feature `slh-dsa-sha2-128s` accepts `root.json` signatures with the
Ed25519 plus SLH-DSA-SHA2-128s hybrid suite.

Run the host tests with `cargo test -p xila-firmware-update-backend`. They use
a slot in memory that rejects writes to flash that is not erased.

See [decision 0075](../../documentation/decisions/0075-verify-firmware-updates-in-the-kernel.md).
