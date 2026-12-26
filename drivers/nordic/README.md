# Nordic drivers

`gpio::NordicGpio` is the GPIO controller of the nRF52840 for the GPIO line
nodes of Core. The board gives it a mask of the pins that other drivers own.

The `uart` Cargo feature enables buffered UART endpoints on the nRF52840.
It is enabled by default. Disable the default features and select `nrf52840`
to build the driver without UART endpoints.

The UART supports eight data bits, one or two stop bits, and no parity or
even parity. Change line settings after queued output finishes. The UART
can drain output or discard it. A discard requests that the transmitter stop. The driver waits for the stop
before it reuses the buffer.
