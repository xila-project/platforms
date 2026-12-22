# 0076. Use one transmit buffer for Nordic UART

- Status: Accepted
- Date: 2026-12-15
- Source: [Issue 327](https://github.com/xila-project/platforms/issues/327)
- Crate: `xila-drivers-nordic`
- Review trigger: A Nordic board needs to accept new output during an active transfer.

## Decision

Keep the Embassy receive ring. Submit one transmit buffer to EasyDMA.
A write can accept up to the buffer capacity when the transmitter is idle.
A write during transmission waits for the buffer, or returns `WouldBlock`
on a non-blocking descriptor.

Use STOPTX to discard the unsent part of the transfer. Reuse its buffer
after TXSTOPPED. A drain waits for transmission or a requested stop to
finish.

The Nordic interrupt handler records framing and parity errors before the
Embassy handler clears the error register. Embassy continues to track
receive overrun. Configure even parity and one or two stop bits when output
has finished. The nRF52840 supports no parity and even parity.

## Impact

The driver needs no additional transmit queue. Consecutive short writes
cannot accumulate in that queue. They can leave an idle gap on the line
between transfers. The full-duplex receive ring continues to run during
transmission and transmit discard.
