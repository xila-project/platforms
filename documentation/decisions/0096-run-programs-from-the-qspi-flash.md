# 0096. Run programs from the QSPI flash of the STM32F746G-DISCO

- Status: Accepted
- Date: 2026-12-24
- Source: Recorded ([Core #689](https://github.com/xila-project/core/issues/689))
- Crates: `xila-drivers-stmicroelectronics`, `xila-board-stm32f746g-discovery`
- Review trigger: A test on a board contradicts the emulator, a driver uses the QSPI flash outside the executor thread, or the package manager installs native programs.

## Context

Core can keep the image of a native program in flash and run it from there (Core
decisions 0400 and 0401). A board must supply the flash region and its mapping.
No board did. This board is the first one because CI already runs its firmware in
an emulator, and because its interrupt handlers run from another flash.

The QUADSPI peripheral has two modes. The indirect mode sends commands. The
memory-mapped mode shows the flash at `0x90000000` and accepts no command. The
erratum sheet ES0334 of the STM32F76x describes three faults of the change
between the modes. The sheet of the STM32F74x, ES0290, lists two of them under the
same titles (2.4.3 and 2.4.4).

## Decision

- The Cargo feature `code_store` of the board enables the store. It is off by
  default.
- The store takes the last 1 MiB of the 16 MiB flash, at `0x90f00000`. LittleFS
  gets a device of 15 MiB, which cannot reach the store. 1 MiB is one region of
  the memory protection unit, which needs a power of two.
- The mode is memory-mapped between two operations. Each operation closes the
  window in the memory protection unit, stops the mapped mode, sends its commands
  and opens the window again. A closed window refuses the speculative reads of the
  processor, which can stop the bus or change the address of a command.
- The change to the mapped mode first reads the status of the flash. If the peripheral
  is still busy after this read, the driver aborts it and waits, with a time limit.
  A busy peripheral ignores the change of the mode. The driver then writes 0 to the
  address register. The status read has no address, so this write starts no command.
  The timeout counter stays off.
- If the flash stays busy past its time limit, the window stays closed. A program that
  continues then causes a fault and a reset. It does not run wrong bytes. The next
  operation that succeeds opens the window again.
- The window is read-only, executable and cached. After a change of the flash, the
  driver removes the range from the data cache and empties the instruction cache.
- A write copies each page of 256 bytes to the stack first, because the source can
  be in the window.
- The lock of the flash does not mask interrupts. They run during an erase, from
  the internal flash.
- On blank storage, the firmware erases the two journal blocks of the store before
  it formats the file system. A power cut between the two repeats both. In every
  other case the firmware erases nothing by itself. If the erase of the journal fails,
  the console shows an error and the format continues. The journal is then not erased
  again, and the store can stay unusable until the flash is erased. If the store does not open, the
  console shows an error and the start continues without it.

## Impact on the design priorities

- RAM: no static RAM. The store takes 76 bytes of heap (Core decision 0400), plus
  the objects of the two partitions. A write takes 256 bytes of stack. In Renode, a
  running test program takes 5,048 bytes of heap, of which 4,096 are its stack. Its
  1,480 bytes stay in the flash.
- Flash memory: the firmware image grows from 376,180 to 379,780 bytes, which is 3,600
  bytes (`release-embedded`, Rust 1.100.0, 2026-12-25). This holds the backend and the
  start of the store. The code that installs and starts a program is not in it, because
  nothing calls it yet. That code and the loader take about 43 KB more (Core decision
  0401). With the feature off, the firmware contains no code of the store.
- Processor time: an operation on the file system also changes the mode two times.
  The first run of code after a change of the flash fills the caches again. Neither
  is measured. An erase of 4 KiB blocks the executor for 250 ms typically and 800 ms
  at most, as before (decision 0054). An installation erases one block for each
  4 KiB of the image.
- Security and stability: the memory protection unit refuses writes to the window.
  The store checks the digest of an image after each start.

## Alternatives that were rejected

- A region in the internal flash. Its smallest sector is 32 KiB, and the store needs
  erase units of 4 KiB or less. An erase there also stops the interrupt handlers.
- A window over the whole flash. The processor then reads file data without the
  driver, and nothing needs that.
- `embassy_embedded_hal::flash::partition::BlockingPartition`. Its lock either masks
  the interrupts during an erase, or cannot be shared by two owners that the
  scheduler requires to be `Send`.
- The indirect mode by default, and the mapped mode for a running program only. The
  store hands out addresses that must stay valid for its life.
- A move or a resize of an existing file system. LittleFS has no safe step for a
  power cut here (Core #1221).

## Consequences

- **A board that already has a file system of 16 MiB does not start with this
  feature.** The mount refuses the size, the firmware writes nothing, and the console
  repeats the message of decision 0055. A firmware without the feature still reads
  the files. Copy them to a computer before you erase the flash. The opposite is also
  true: a firmware without the feature refuses the file system of 15 MiB.
- No code uses the store outside of the test yet. The package manager does not
  install native programs in it.
- Code that runs from the window must stay on the executor thread. An interrupt
  handler must not read the window.
- Renode shows the flash at `0x90000000` in both modes and has no caches. Its test
  checks that commands work after the mapped mode, that the window opens for
  reads and execution, that a write copies its source, the relocated addresses and the
  recovery after a reset.
- The test does not check the start of the mapped mode, the caches, the errata, the
  timing, a window that stays open during an operation, a missing erase or a missing
  erase of the journal. The host test of the root file system covers the refusal of a
  file system of 16 MiB. See Platforms #465 for the checks on a board. They include the
  abort of the mapped mode, and a peripheral that is still busy after the status read:
  in Renode it is never busy.

## References

- [Core #689](https://github.com/xila-project/core/issues/689)
- [Core #1221](https://github.com/xila-project/core/issues/1221)
- [Core decision 0400](https://github.com/xila-project/core/blob/main/documentation/decisions/0400-store-immutable-images.md)
- [Core decision 0401](https://github.com/xila-project/core/blob/main/documentation/decisions/0401-run-native-images-from-the-code-store.md)
- [Platforms #465](https://github.com/xila-project/platforms/issues/465)
- [0054. STM32F746G-DISCO: storage, memory and emulator](0054-stm32f746g-discovery.md)
- [0055. Format only blank storage at boot](0055-format-only-blank-storage.md)
