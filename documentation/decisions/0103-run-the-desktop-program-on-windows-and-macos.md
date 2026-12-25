# 0103. Run the desktop program on Windows and macOS

- Status: Accepted
- Date: 2026-12-25
- Source: Recorded (https://github.com/xila-project/platforms/issues/768)
- Crates: `xila-drivers-std`, `xila-drivers-native`, `xila-native-example`
- Review trigger: An update of LVGL, a heap that needs more than 64 GiB in one region, or native programs on Windows or macOS.

## Context

The native example ran only on Linux. Three things differ on Windows and macOS.

The heap of the native drivers grows in place. Linux does this with `mremap`.
macOS and Windows have no such function. macOS often puts another mapping
directly behind a region, and a heap of 512 MiB then stopped a test.

The Microsoft ABI makes each C enumeration signed. The GNU ABI makes an
enumeration without negative values unsigned. bindgen then gives other Rust
types to the LVGL constants, and the graphics of Core does not compile.

Programs for the Microsoft ABI need `VCRUNTIME140.dll` by default. A new
Windows computer does not have it.

## Decision

- **Heap.** On Windows and macOS, each region reserves 64 GiB of addresses. The
  system gives memory only for the part that the heap uses. So 64 GiB is the
  largest size of a region. Linux keeps `mmap` and `mremap`.
- **Bindings.** On Windows, bindgen reads the LVGL headers for the GNU target,
  with the record layout of Microsoft (`-mms-bitfields`). The C code itself is
  compiled for the Microsoft target.
- **C runtime.** On Windows, programs contain the C runtime (`crt-static`).
- **Control+C at a prompt that hides its input.** The result is the same as in
  [decision 0059](0059-cancel-hidden-native-input.md): the read gives zero bytes
  one time, and the prompt restores echo. The method differs. Windows sends the
  key to the console handler of the program, and the handler calls
  `cancel_hidden_input`. A program without this handler ends, and echo stays off.

The bindings are safe for LVGL 9.6.1 with the configuration of this repository.
A comparison of the two targets with Clang 22 on 2026-12-25 gave these results:

- The 171 structures have the same size, alignment, offsets and bit positions.
- Each of the 812 enumeration values is in the signed 32-bit range, so each
  enumeration has 4 bytes on both targets.
- 18 bit fields have an enumeration type, which is signed for Microsoft. Only
  `LV_BORDER_SIDE_INTERNAL` becomes negative. LVGL tests it with `&`, so the
  result is correct.

## Impact on the design priorities

The change is only for computers. It adds no code or static data to a board
image. A reservation uses addresses and no memory.

## Alternatives that were rejected

- **A new region for each growth.** An allocation larger than the free part of
  each region then fails, and the manager has a fixed number of regions.
- **Casts at each LVGL constant.** The code of Core and Applications uses the
  constants in many places, and no other system needs the casts.
- **The GNU target for the complete program.** Most Rust programs for Windows
  use the Microsoft target, and the GNU target needs one more linker.
- **The installer of the Microsoft runtime.** A person must then install it
  before the first start.

## Consequences

- An update of LVGL needs a new comparison of the two targets. bindgen does not
  report a difference.
- An executable region on macOS grows without the execute permission. No program
  uses this: only Linux runs native programs.
- On macOS with an Apple processor, the heap gives no executable memory.
- In input that is not hidden, Control+C on Windows is an event for the program,
  as on Unix.

## References

- `drivers/std/src/memory/unix.rs`, `drivers/std/src/memory/windows.rs`
- `drivers/std/src/console/terminal_windows.rs`
- `.cargo/config.toml`
- https://github.com/xila-project/core/issues/1526
