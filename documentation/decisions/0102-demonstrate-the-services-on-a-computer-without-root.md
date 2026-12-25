# 0102. Demonstrate the services on a computer without root

- Status: Accepted
- Date: 2026-12-25
- Source: Recorded in this change
- Crates: `xila-native-example`
- Review trigger: a board image contains the services, the runtime image gets a network, or the native example gets an interface that uses the sockets of the host

## Context

The packages `modbus_mqtt` and `sensor_node` of Applications run without a
screen. Their tests in Applications run them in the test process, without the
assembly of a product. No image contained the MQTT device, the TCP client, the
supervisor of the services and an installer that accepts services together. A
buyer without a board could not see them.

The native example connects through a TAP interface. The setup of this interface
on the host needs root and changes the firewall.

## Decision

- The native example always mounts the MQTT and TCP client devices, installs the
  services of packages and starts them. These functions have no Cargo feature,
  because the example runs only on a computer.
- `mise run run:demonstration` builds the runtime and the packages, installs one
  package with the public commands, and shows the messages of the broker.
  `mise run test:demonstration` does each step and compares the messages.
- Xila, the broker and the simulated device run in a new user and network
  namespace. This needs no root and changes nothing on the host. No other
  computer can connect to the broker, which accepts each client.
- Xila has no address in `127.0.0.0/8`, so it sends packets for `127.0.0.1` to
  its gateway, which is the host side of the interface. The setting
  `route_localnet` lets Linux accept them. The servers listen on `127.0.0.1`
  only.
- A process outside the namespace can open the connections to a real device and
  to a real broker. A socket in the file system connects the two sides.
- The broker is aMQTT, whose client also shows the messages. `run.py.lock` holds
  the versions and the digests of the Python packages.
- The namespaces include the processes, so none stays after an error.
- With a real broker, the program reads only the topics of the service. At the
  end, it removes the retained messages that it created.
- The package is not the release package: its size is not reduced, and a new key
  signs it.
- The test has its own workflow, so a failure stops no publication and no merge.
  It runs when the demonstration, the native example or the locked services
  change, and once a week.

## Impact on the design priorities

RAM and flash memory: no board image changes. CPU time: the supervisor reads one
empty directory at each start of the native example. Security: a package gets a
service only with `--allow-services`, as on a board. Maintainability: one
program and one shell script, without a new crate.

## Alternatives that were rejected

- The TAP interface of `mise run network:setup`. It needs root, and the broker
  would listen on an interface of the host.
- A login on a pseudo terminal and the file transfer. `xila-runtime` runs the
  same commands as root on the same disk, without a password in a script.
- Mosquitto if it is installed. The runner has none, so this second path would
  have no test. `--broker` connects a Mosquitto.
- A test in Rust with a small broker in the test process. Applications has such
  tests. They do not check a real broker or the assembly of the native example.

## Consequences

- The demonstration needs Linux with unprivileged namespaces. Ubuntu 24.04 and
  later block them by default. The continuous integration permits them.
- With `--device` or `--broker`, Xila connects to the relay first. A real server
  that refuses the connection then looks like one that closes it.

## References

- [Applications decision 0067](https://github.com/xila-project/applications/blob/main/documentation/decisions/0067-read-modbus-devices-in-a-service-without-a-screen.md)
- [Applications decision 0070](https://github.com/xila-project/applications/blob/main/documentation/decisions/0070-share-the-common-part-of-the-mqtt-services.md)
