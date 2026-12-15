# 0069. Keep one accepted CAN frame across readiness probes

- Status: Accepted
- Date: 2026-12-15
- Source: Recorded (https://github.com/xila-project/platforms/issues/333)
- Crates: `xila-drivers-espressif`
- Review trigger: esp-hal exposes a non-destructive receive probe that can identify the first frame and its format

## Context

The Espressif Two-Wire Automotive Interface (TWAI) can accept a frame of
the wrong identifier format. A list of two or more filters also needs a
software check. The receive count alone cannot show whether a CAN read
can return a frame.

## Decision

Use the esp-hal receive operation in the task that probes the controller.
Check the identifier and its format. Keep the first accepted frame or
receive error in one slot until the next read. Keep the hardware filter
for a single entry. Limit each pass to the number of frames pending at
entry. The interrupt handler only signals the task and masks the receive
interrupt until the task can make progress.

## Impact on the design priorities

- RAM and flash memory: on the WT32-SC01 Plus with `can`, the application
  image grows by 2,912 bytes and static data grows by 16 bytes. The slot
  requires no heap allocation.
- CPU time: each `readiness` call runs one HAL receive check on the idle
  path and one per rejected frame, and enters a critical section to
  re-arm the receive interrupt when the FIFO is empty.
- Security and stability: the slot holds at most one frame or receive
  error, and identifier-format and remote data-length validation remain in
  the calling task. To avoid depending on a level-triggered Receive
  interrupt after a rejected batch, `readiness` and `try_receive` drain
  until `num_available_messages()` is zero and `readiness` checks the
  count again after re-arming `rx_int_ena`. On the original ESP32 (which
  has no per-entry `miss_st` flag), an active overrun status with an empty
  FIFO clears `clr_overrun` directly so `readiness` and `try_receive`
  cannot diverge, and a non-empty FIFO routes through the filtered
  receive path.
- Maintainability: the adapter wraps `Twai` in a `RefCell` and isolates
  queue probing and filter matching in `ReceiveBuffer`.

## Alternatives that were rejected

- A second queue needs more memory and duplicates the controller queue.
- Reading the identifier directly from registers duplicates part of the
  frame decoder and the checks for lost receive entries in esp-hal.
- Filtering in the interrupt handler makes interrupt time depend on the
  traffic and the filter list.

## Consequences

Repeated probes return the same pending result. A successful filter
replacement discards the slot. After a pass that rejects all frames,
the task drains any frames that arrived during the pass, enables the
receive interrupt again, and re-checks the queue count.

## References

- [Read readiness after exact filtering](https://github.com/xila-project/platforms/issues/333)
- [Hardware validation on WT32-SC01 and WT32-SC01 Plus](https://github.com/xila-project/platforms/issues/535)
- [Automated QEMU SocketCAN tests](https://github.com/xila-project/platforms/issues/536)
- [Espressif drivers](0019-espressif-esp-hal.md)
