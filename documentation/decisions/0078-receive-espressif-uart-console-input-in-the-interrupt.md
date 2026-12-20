# 0078. Receive Espressif UART console input in the interrupt handler

- Status: Accepted
- Date: 2026-12-20
- Source: Recorded (https://github.com/xila-project/platforms/issues/590)
- Crates: `xila-drivers-espressif`
- Review trigger: the console gets hardware flow control or DMA reception, the input queue becomes smaller than one console protocol frame, or the future does more than move bytes

## Context

The UART console has no flow control. Its receive FIFO holds 128 bytes,
which is 11 ms of input at 115200 baud. One executor runs all tasks. On
the WT32-SC01, one executor poll can take 95 ms during a file upload. The
receive task then loses bytes, and `xila device push` fails. The host
sends one frame of at most 248 bytes, then waits for the reply.

## Decision

Poll the UART receive future from its waker. The interrupt handler of
esp-hal calls the waker, so the future runs in the interrupt handler. It
moves the bytes to the console input queue, which holds 256 bytes. The
transmit task does not change. USB consoles have flow control, so their
receive tasks stay tasks. All consoles record lost input with a flag, and the
next read of standard input writes the warning.

## Impact on the design priorities

- RAM and flash memory: on the WT32-SC01 with `development_transfer`, the
  net RAM change is -4 bytes. `.bss` grows by 24 bytes. The console task
  future shrinks from 400 to 180 bytes. The receive future takes a heap box
  of 192 bytes. The application image grows by 160 bytes.
- CPU time: the input path runs in the interrupt handler and not in a task.
- Security and stability: 100 of 100 uploads of 100 to 4096 bytes pass,
  against 62 of 100 before.
- Stack: the handler runs on the stack of the thread that it interrupts.
  Each stack that can take the UART interrupt needs that room: the main
  stack, the threads of `esp-rtos` with Wi-Fi, and coroutine stacks. The
  direct calls below the waker use about 420 bytes of stack frames. This
  static sum does not include the frames of `esp-hal` before the waker or
  the indirect calls to the wakers of the readers. The interrupt handler does
  not format log messages. It sets a flag, and the next read of standard
  input writes the warning about lost input.
- Maintainability: one small module holds the waker and its future.

## Alternatives that were rejected

- A receive FIFO threshold of 16 bytes instead of 64 gives the task 9.7 ms
  instead of 5.6 ms. 66 of 100 uploads pass.
- A second executor on a software interrupt needs a software interrupt,
  a second executor and a second path in the executor pender.
- A larger buffer between the interrupt handler and the task needs RAM.
- The automatic XON/XOFF flow control of the ESP32 UART needs a host that
  honours XOFF. The binary frames of the console protocol would also need
  the bytes 0x11 and 0x13 escaped.
- Smaller or repeated frames in the console protocol make transfers slower
  or larger, and do not help other input.

## Consequences

The future must do short work that is safe in an interrupt handler. Input
can still be lost while interrupts are masked for more than 11 ms. Input
that is longer than the queue can still be lost while no task reads it.
The warning about lost input appears only when a task reads standard input.

## References

- [The serial console drops input](https://github.com/xila-project/platforms/issues/590)
- [Espressif drivers](0019-espressif-esp-hal.md)
