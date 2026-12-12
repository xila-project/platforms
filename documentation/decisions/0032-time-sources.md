# 0032. Time sources per platform: build date, time zone, network time, real-time clock

- Status: Accepted
- Date: 2026-11-26
- Source: Recorded (https://github.com/xila-project/platforms/pull/238)
- Crates: `xila-drivers-espressif, xila-firmware-espressif, xila-nano-33-ble-example, xila-native-example, xila-wasm-example`
- Review trigger: a board gains a clock that survives power-off or the RTC ceiling rejects a valid time

## Context
Boards differ in what keeps time. The Nano 33 BLE has no clock that survives a
power cycle. The ESP32 boards have an internal real-time clock (RTC). That RTC
loses its value on power-off. Boards with Wi-Fi can set the time from the
network.

## Decision
A board without a persistent clock seeds its clock from the build date.
`SOURCE_DATE_EPOCH` keeps the builds reproducible
(`examples/nano_33_ble/build.rs`). The Espressif firmware, the native example
and the browser example load the stored time zone at start-up. They hand it to
every task as `TZ`. A missing or invalid setting gives UTC with one warning.
The seed images write UTC into `/configuration/system/time_zone.json`
(platforms#238). ESP32 boards with Wi-Fi start the Simple Network Time Protocol (SNTP)
service after the
network is up. The device then sets UTC from the network instead of keeping the
build date (platforms#235). The ESP32 internal RTC accepts writes only within
the build date and the build date plus one century. The always-on store
registers keep garbage after a power-on reset (platforms#239).

The native example starts with the host clock. When it starts SNTP for
verified HTTPS, it passes the build date to both SNTP and TLS as the
minimum accepted UTC. The build takes this date from `SOURCE_DATE_EPOCH`
when set. Direct Cargo builds use the current UTC when it is unset.

## Impact on the design priorities
Flash memory, measured: loading the time zone on the Nano 33 BLE would cost
4,960 bytes of its 448 KiB region. The Nano therefore ships without it
(platforms#238). Stability: the century ceiling rejects garbage in the RTC
registers instead of taking it as a valid time. RAM, CPU time: not measured.

## Alternatives that were rejected
Trusting the RTC registers after a power-on reset. Rejected by the garbage
finding in platforms#239. Keeping the build date forever on networked boards.
Rejected because SNTP gives the real time once Wi-Fi is up.

## Consequences
Every board gets a defined time floor: the build date. When it can, it gets a
better source (RTC, SNTP). The time zone is a setting. The seed images seed it
as UTC.

## References
- https://github.com/xila-project/platforms/pull/235.
- https://github.com/xila-project/platforms/pull/238.
- https://github.com/xila-project/platforms/pull/239.
- `examples/nano_33_ble/build.rs`, `drivers/espressif/src/real_time_clock.rs`.
