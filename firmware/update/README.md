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
partition table digest, the floors and the image size. A rejected header never
changes the flash. Before the first erase, the backend makes sure that the
boot state does not select the slot. It then writes the image, hashes it,
reads the slot back and hashes it again before `ACTIVATE` can make it the next
boot slot. After `ACTIVATE`, it refuses new streams until the next start.

A stream that ends after the signature of `root.json` holds no update. The
backend verifies `root.json` and raises the stored `root.json` floor at
`FINISH`. It changes no other flash. `ACTIVATE` then refuses.

The floors are the lowest security version and the lowest `root.json` version
that an update must have. The board stores them in flash. They rise to the
versions of an update only after that update confirms itself. The board also
gives the security version and the lowest `root.json` version that its
firmware was built for. These values apply also when the board lost the stored
floors.

The `esp_idf` module implements `Slot` for the ESP-IDF bootloader with
application rollback, on any flash that implements its `Flash` trait. It
writes the entries of the `ota` data partition itself, so that one write
selects the slot and sets the trial state. It keeps the floors in two copies
in the `update-floors` partition (type `0x40`, subtype `0x00`, two sectors).
When no valid floor record exists and at least one sector is not erased, it
logs one error message for each `EspIdfSlot` instance and returns zero stored
floors (the build floors still apply). Two erased sectors look like a fresh
partition and log nothing. Decision 0075 gives the order of the flash writes.

The Cargo feature `slh-dsa-sha2-128s` accepts `root.json` signatures with the
Ed25519 plus SLH-DSA-SHA2-128s hybrid suite.

Run the host tests with `cargo test -p xila-firmware-update-backend`. They use
a slot in memory that rejects writes to flash that is not erased and writes to
a slot that the boot state selects. The `esp_idf` tests cut the power after
each flash operation and start the flash with a model of the bootloader.

See [decision 0075](../../documentation/decisions/0075-verify-firmware-updates-in-the-kernel.md).
