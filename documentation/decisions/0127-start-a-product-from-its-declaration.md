# 0127. Start a product from its declaration

- Status: Accepted (supersedes 0037, the `run(Board)` entry point of the WT32-SC01 Plus in 0023, and the rejection of a single entry point in 0104 for the products that use `xila-system`)
- Date: 2026-12-31
- Source: Recorded ([platforms#955](https://github.com/xila-project/platforms/issues/955))
- Crates: `xila-system`, `xila-native-example`, `xila-startup-application`, `xila-firmware-espressif`, `xila-board-wt32-sc01-plus`
- Review trigger: a product needs a different order of the start, an image grows by more than the noise of the link-time optimization (about 1,600 bytes) when it moves to the crate, or the Cortex-M boards can use the crate with no more flash memory

## Context

Each product had its own copy of the start: the managers, the storage, the devices, the
accounts, the programs, the services, the sessions and the shutdown. The copies had
different orders with no reason for most differences. A reader had to know the complete
start to find what a product has. A product outside this repository had to copy it.

Decision 0037 shared the steps of the two native binaries only. Decision 0104 shared
steps of the Cortex-M boards as macros, and rejected one generic entry point because the
order is then not visible in the board.

## Decision

- The crate `firmware/system` (package `xila-system`) knows how, and in which order, a
  product starts. It has no driver, no chip and no application.
- A product is one expression that says what it has: a name and a `Base`, then
  devices, accounts, graphics, network, programs, services, steps and sessions. The order
  of the calls has no effect.
- The pins, the clocks and the drivers of a board stay typed Rust code in the board, in
  another file than the declaration.
- Code that only one product has is a `Step` at the end of a named `Stage`.
- Each call stores the function that does its work. The linker removes the parts that
  no product declares, with no Cargo feature. A feature stays only where Core has one.
- The fault of a part goes to one function. Its default writes a line in the log, and
  the start continues. A product that needs the part gives its own function with
  `on_failure`. The storage, the standard devices and the environment stop the start.
- The crate that has a Cargo feature gives the list of the parts of this feature. A
  product does not test a feature that another feature enables in a dependency only: the
  part is then absent from the image with no error.
- `System::plan` describes a declaration on the computer and finds its errors. The tests
  of the desktop product and of `xila-runtime` compare the paths with a list.
- The desktop product, `xila-runtime` and the Espressif boards use the crate. The WT32-SC01
  Plus has its declaration in `product.rs`, and its pins and drivers in `hardware.rs`. The
  other Espressif boards fill the `Board` structure, and `firmware/espressif` makes the
  declaration from it.
- `tools/ci/image_files.py` compares the devices and the programs in the image of each
  Espressif board with a list. It finds types, not paths: it does not find the loss of one
  of two paths that have the same type.

The Cortex-M boards keep decision 0104 and `firmware/cortex_m`. A trial with the
Arduino Nano 33 BLE added 5,796 bytes of flash memory (333,608 to 339,404 bytes), and flash
memory comes before maintainability.

## Impact on the design priorities

- RAM: a `Step`, a device and a program are entries on the heap until their stage. Each
  step has its future in its own heap block, which is free again after the step.
- Flash memory: all tasks of the start have one type, because `task::Manager::spawn` has
  one copy of about 1 KB for each type.
- CPU time: the desktop product does not start slower. The median was 299 ms
  (274 to 309 ms) before and 283 ms (230 to 332 ms) after the change. The ranges overlap.
  Measured on 31 December 2026 with a development build, before the last corrections, against
  an earlier `main`.
- Security and stability: one place gives the devices their group and permissions. The
  services stop before the storage closes in each product.
- Maintainability: this is the main gain. The file `main.rs` of the desktop product goes
  from 707 to 205 lines of code without comments.

## Alternatives that were rejected

- Fields that the start tests, such as an optional account loader. The compiler cannot
  remove the code behind the test. An early version kept the startup application and two
  account loaders in a product that did not use them: 5.4 KB on the Arduino Nano 33 BLE.
- A macro that describes the board pins. Decision 0037 gives the reason: the differences
  between the boards go out of sight.
- One statement for each step in place of one expression. The size is the same: 40 bytes
  less on the Arduino Nano 33 BLE and 168 bytes more on the WT32-SC01 Plus.
- A compile error that names the missing Cargo feature when a product declares graphics
  or a network. It needs two traits for a text that the README of the crate can give.

## Consequences

- The order of the start is in the documentation of the crate and in `System::start`, not
  in the product.
- A change of the order changes all products that use the crate.
- The declaration of a board owns real peripherals. It has no plan and no test on the
  computer.
- `Stage` has only the points that a product uses. A new need adds a point.

## References

- [`firmware/system/README.md`](../../firmware/system/README.md)
- [0023](0023-espressif-board-layout.md), [0030](0030-startup-application.md), [0037](0037-shared-native-startup-steps.md),
  [0104](0104-share-the-startup-of-the-cortex-m-boards.md)
