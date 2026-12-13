# Shared platform drivers

## Serial console output

The `serial-console-output` Cargo feature provides the output queue and log
handling for serial consoles. The `usb-console` and `uart-console` features
enable it. These transports keep the latest messages while a host is absent.
Their logger can overwrite old bytes even when a host is connected.

Espressif and STM32 enable `serial-console-output` for their own transports.
Their writers wait for space. The logger queues whole lines and drops messages
when the queue fills. During an interactive session, the log gate skips
informational messages and limits warnings and errors.
