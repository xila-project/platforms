# 0095. Guard packaged services after a reset

- Status: Accepted
- Date: 2026-12-24
- Source: Recorded ([Platforms #554](https://github.com/xila-project/platforms/issues/554))
- Crates: `xila-firmware-espressif`, `xila-drivers-espressif`
- Review trigger: A board cannot retain a word across a software reset, or a deployment needs automatic recovery after a watchdog reset.

## Context

A packaged service can start without a login. If it causes a firmware panic,
the board can restart before an operator can remove the service file. The
limits on individual service restarts in Core do not survive a board reset.

The optional crash recorder counts consecutive crashes. Its `mark_stable`
clears the count when sessions have started and uptime reaches ten seconds.
A slow boot can reach that limit before the first service runs. A service
can also fail later, for example when Wi-Fi connects. Several Wi-Fi boards
have no crash recorder.

## Decision

When `services` is enabled, reserve one word in the fast memory of the
real-time clock. Startup clears this memory on power-up. A software reset
preserves the word. The word counts the starts of the packaged services that no
stable run followed.

Read the word after the boot task takes its snapshot of runtime tasks. If the
count is below the limit, increment it before starting the supervisor.
Otherwise, skip all packaged services and warn on the console. Continue with
the usual sessions. The limit is 3. A value above 3 is not a count, so the
guard starts a new count.

With crash reports, the limit is 2. The crash loop limit of Core is 3: the
third panic in a row stops the board before the next start can skip the
services.

Clear the count after 10 minutes of uptime. The next unrelated reset then does
not find an old count. If the services were skipped, count a new start and
start them at that time, so that an unattended board recovers. The board power
controller clears the count immediately before a requested restart. A panic
bypasses that controller. The crash recorder continues to use its own counter
and stability rule.

One start is not enough. A single brownout, watchdog reset or panic that no
service causes would stop the services of an unattended board until a person
acts.

Start the supervisor outside the snapshot. The shutdown procedure must
stop its descendants before it commits storage. The existing null device
supplies standard input. The console supplies standard output and error.

## Impact on the design priorities

- RAM and flash memory. The guard reserves four bytes of retained RAM.
  It writes no flash. The WT32-SC01 Plus comparison reports the changes in
  flash payload, static RAM and retained RAM separately.
- Processor time. The guard runs at startup and restart. The lifecycle loop
  compares the uptime until the count is cleared. It needs no new task or timer.
- Security and stability. After 3 failed starts, the console is available for
  recovery for 10 minutes. Core runs the services of each
  package as their own user (Core #1304).
- Maintenance. All five Wi-Fi boards use the same guard. The `services`
  feature enables it without enabling crash reports.

On 2026-12-24 the generic ESP32-C3 builds used Rust 1.100.0, the
`release-embedded` profile and the default board features. Only the second
build added `services`. The flash payload includes code that runs from RAM
and the initial data. It excludes image headers and padding.

| Memory in bytes | Disabled | Enabled | Increase |
| --- | ---: | ---: | ---: |
| Flash payload | 1,249,914 | 1,260,768 | 10,854 |
| Static RAM | 263,388 | 263,404 | 16 |
| Retained RAM | 0 | 4 | 4 |

## Alternatives that were rejected

- Skip the services after one unexpected reset. An unrelated reset then stops
  them until a person acts.
- Clear the crash recorder counter later, in `mark_stable`, and use it for the
  services. This requires the crash recorder on every board.
- Keep skipped services off until the next start of the board. A board that
  nobody visits then loses its services after three unrelated resets.
- Record each start in the file system. This adds flash writes and needs
  durable storage before a service starts.
- Use the reset reason alone. A panic and a requested restart can both
  cause a software reset.

## Consequences

A service that causes a reset soon after its start gets 3 starts (2 with crash
reports). Then the console stays for 10 minutes, the board starts the services
again, and the cycle repeats. A service that causes a reset after more than 10
minutes causes a loop with a period of at least 10 minutes. The console is
usable in each period.

The count stays after a panic, a watchdog reset, a brownout that the chip
reports as a system brownout and a reset from the USB Serial/JTAG controller,
for example after flashing. `reboot` and a power-up clear it. On the ESP32-S3
and the ESP32-C3, the chip can report a brownout as a power-up. This clears the
count, so the guard cannot stop a service that causes such a brownout.

The guard does not help when a service blocks the console without a reset: a
power cycle starts the service again. It also cannot stop an application that
deliberately requests an orderly restart. These reset types come from the code
of `esp-hal`. No board test confirms them.

## References

- [Core decision 0381](https://github.com/xila-project/core/blob/main/documentation/decisions/0381-start-packaged-services-from-one-file-each.md)
- [Restart after a panic](0087-restart-espressif-boards-after-a-panic.md)
- [Service identities](https://github.com/xila-project/core/issues/1304)
