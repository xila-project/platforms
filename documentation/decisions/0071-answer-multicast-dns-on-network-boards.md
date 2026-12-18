# 0071. Answer multicast DNS queries on the WT32-SC01 Plus, the classic WT32-SC01 Wi-Fi build and the native host

- Status: Accepted
- Date: 2026-12-18
- Source: Recorded ([platforms#382](https://github.com/xila-project/platforms/issues/382))
- Crates: `xila-firmware-espressif`, `xila-board-wt32-sc01-plus`, `xila-board-wt32-sc01`, `xila-native-example`
- Review trigger: a board with a network interface needs its flash for another feature, or the responder grows past 32 KiB on a board

## Context

Core has a multicast DNS responder behind the `multicast_dns` Cargo feature
(Core decision 0349, Core#1125). No Platforms board enabled it, so a board on
a network was reachable only by its IP address. Boards with a network
interface: the WT32-SC01 Plus and the classic WT32-SC01 (Wi-Fi), the native
host (TAP) and the ESP32-P4 Function EV Board (Ethernet).

## Decision

- The `xila-firmware-espressif` feature `multicast-dns` starts
  `xila::network::multicast_dns::Service` when Wi-Fi comes up. It needs `wifi`
  and adds no code when it is off.
- The WT32-SC01 Plus enables `multicast-dns` in its default features.
- The classic WT32-SC01 enables it with its `wifi` feature, because its Wi-Fi
  build keeps 889,008 bytes free in the 3,276,800-byte firmware partition with
  the responder on.
- The native example enables `xila/multicast_dns` and starts the service on its
  TAP interface when networking is enabled. The host has no flash limit.
- The ESP32-P4 Function EV Board stays opt-in: its Ethernet interface is not
  started by this change.

The host name comes from `/configuration/system/multicast_dns.json`. Without
the file, the board answers as `xila-` followed by six hexadecimal digits of
the interface hardware address.

## Impact on the design priorities

Measured on 2026-12-18 with Rust 1.100.0 (esp toolchain), default builds with
and without the feature, ELF sections and the `espflash save-image`
application image.

| Board | Application image (bytes) | Change (bytes) | Static RAM (bytes) | Change (bytes) | Free in partition (bytes) |
|---|---:|---:|---:|---:|---:|
| WT32-SC01 Plus | 2,845,408 of 4,194,304 | +22,016 | 236,692 | +24 | 1,348,896 |
| WT32-SC01 Wi-Fi build | 2,387,792 of 3,276,800 | +24,192 | 131,920 | 0 | 889,008 |

- RAM: 24 bytes of static data on the WT32-SC01 Plus, none on the classic
  Wi-Fi build. At run time the responder keeps a 768-byte receive buffer, a
  286-byte transmit buffer and a 143-byte scratch buffer on the heap (Core
  decision 0349), from the PSRAM heap on both boards.
- Flash memory: 22,016 bytes on the WT32-SC01 Plus and 24,192 bytes on the
  classic Wi-Fi build. The classic Wi-Fi build has no link-time optimization,
  which makes the feature costlier there. Both application images stay inside
  their flash budgets (`tools/ci/size_budgets.toml`). The budgets cover the
  default images only: the static RAM of the classic Wi-Fi build (131,920
  bytes) is above the 114,688-byte static RAM budget of its default build, and
  CI reports no budget for the Wi-Fi-only build.
- CPU time: the service task sleeps between UDP socket events and the probe,
  announcement and interface check deadlines.
- Security and stability: the configuration file is read only when root owns
  it and no other user can write it. Packet parsing bounds all lengths and is
  fuzzed (Core decision 0349).
- Maintainability: one Cargo feature in the firmware crate, one line in each
  board manifest.

## Alternatives that were rejected

- Enable the responder only on the WT32-SC01 Plus and the native host: rejected
  after measuring the classic WT32-SC01 Wi-Fi build. It keeps 889,008 bytes
  free with the responder on, so the flash margin allows it.
- Enable it on every board with a network interface, including the ESP32-P4
  Function EV Board: deferred. Its Ethernet bring-up is separate work, and no
  release image carries it yet.

## Consequences

A board with Wi-Fi is reachable as `<host name>.local` without a DHCP lease
lookup. Boards with tight flash budgets can leave `multicast-dns` off at
compile time, and a board that compiles it in can switch it off at run time
through `/configuration/system/multicast_dns.json`.

## References

- [platforms#382](https://github.com/xila-project/platforms/issues/382)
- [Core#1094](https://github.com/xila-project/core/issues/1094), [Core#1125](https://github.com/xila-project/core/issues/1125), Core decision 0349
- `firmware/espressif/src/lib.rs`, `examples/native/src/main.rs`
