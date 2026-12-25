# 0106. Keep the Wi-Fi profile in a versioned JSON file without an address

- Status: Accepted
- Date: 2026-12-26
- Source: Recorded (https://github.com/xila-project/platforms/issues/764)
- Crates: `xila-drivers-espressif`
- Review trigger: a release needs a static address on a Wi-Fi board, or more than one saved network

## Context

The station profile was `/configuration/system/wifi`: lines without a version
for the network name, the passphrase and an optional static IPv4 address. An
empty passphrase line meant an open network. The interface then had two stored
address configurations, because Core owns the address of an interface
(record 0421 of Core). The format cannot change after a release without the
loss of the saved network.

## Decision

The profile is `/configuration/system/wifi.json`:

```json
{"version":1,"ssid":"...","authentication":"wpa2_personal","credential":"..."}
```

`version` is an exact check. A reader ignores an unknown field. A change that a
reader must not ignore increases `version`. The network name is UTF-8.

The profile holds no address. When Core stores the configuration of the
interface (`network_persistent_configuration`), the mount applies it, and the
driver answers `GET_HARDWARE_ADDRESS` for the first DHCP request. Without this
feature, the driver starts DHCP after the mount.

## Impact on the design priorities

RAM: the file buffer moves from the future of the radio task to the heap, and
exists only during a read or a write. Flash memory: the profile uses
`miniserde`, which the firmware already links. The size change is in the size
report of the pull request.

## Alternatives that were rejected

- Keep the address lines. Two files then configure one interface.
- Keep lines and add a version line. Each new field needs a new position.
- Enable `network_persistent_configuration` on each Wi-Fi board now. It costs
  flash memory, and no release needs a static address.

## Consequences

A device with the earlier file does not read it, and a person enters the
network again. No Wi-Fi board keeps a static address through a restart until it
enables `network_persistent_configuration`.

Core removes the profile at a factory reset, and the `wifi forget` command of
Applications reads the network name from it. Both use this path.

A board with an earlier build needs a new storage image. The earlier file
`/configuration/system/wifi` stays and holds the password until that image is
written. A factory reset and `wifi forget` do not remove it. To remove it
without a new image, run `rm /configuration/system/wifi` in a root shell.

## References

- https://github.com/xila-project/platforms/issues/764
- https://github.com/xila-project/platforms/issues/355
