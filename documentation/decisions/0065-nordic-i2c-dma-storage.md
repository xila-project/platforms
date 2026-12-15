# 0065. Keep Nordic I2C DMA buffers owned by the controller

- Status: Proposed
- Date: 2026-12-15
- Source: [Platforms issue 326](https://github.com/xila-project/platforms/issues/326)
- Review trigger: TWIM gains a hardware abort that guarantees EasyDMA has stopped.

## Context

A target can hold the I2C clock low during a transfer. The hardware can continue
to access DMA buffers after software requests STOP. The nRF52840 product
specification identifies STOPPED as the event that confirms DMA completion.

## Decision

Use controller-owned DMA storage. The Nano 33 BLE reserves 128 bytes when it
mounts the bus. This storage holds any device-node transaction. A larger run
can use a temporary heap allocation. The driver validates every run before
it starts the transaction.

Combine adjacent segments in the same direction. Use TWIM shortcuts for a read
followed by a write, and suspend after a write when another run follows.
These sequences preserve repeated START and the final STOP.

On timeout, request STOP and wait for a bounded time. Keep the DMA storage
reserved until STOPPED is observed. A subsequent call can use the controller
once the target lets the STOP complete. If SDA is still low at the next
transfer, use GPIO clock pulses to clear the bus.

## Alternatives

Using caller memory directly would avoid the copies. If STOP remains pending,
the caller could reuse or free that memory while EasyDMA still owns it.
Waiting indefinitely for STOPPED would keep the memory valid and could block
the task indefinitely.

## References

- [nRF52840 product specification, TWIM](https://docs.nordicsemi.com/r/bundle/ps_nrf52840/page/twim.html)
