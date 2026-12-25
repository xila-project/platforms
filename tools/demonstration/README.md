# See a Xila service work without a board

Xila reads an energy meter over Modbus TCP and publishes its values to an MQTT
broker. This page runs the service of that function on your computer, built from
the same source as the package for a board. The meter is a simulation. The
broker is aMQTT.

**No board ran these services yet.** No board image has all the functions that
they need. The package of this page is also not the release package: the build
does not reduce its size, and signs it with a new key.

You need:

- Linux with `ip` (package `iproute2`) and [mise](https://mise.jdx.dev).
- The native build packages of the [README](../../README.md). Their installation
  needs root. The demonstration itself does not, and it changes nothing in the
  network of your computer.
- Namespaces without root. Ubuntu 24.04 and later block them. This command
  permits them for all programs until the next restart, so it removes a
  protection: `sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0`.
  The same command with the value 1 sets the protection back.

The program checks the computer first. The first build then compiles the complete
system. On a shared computer with 4 build jobs, one run took 7 minutes and one
took 17 minutes, without the download of the tools.

## Start

```sh
mise run run:demonstration -- modbus_mqtt
```

The program installs the signed package on a new disk, copies the configuration,
and starts Xila. The values arrive about 1 second after the start. The first
message describes a value to Home Assistant:

```text
  mqtt | homeassistant/sensor/modbus-meter/voltage/config = {"name":"Voltage","unit_of_measurement":"V","unique_id":"...
  mqtt | modbus/meter/availability = available
  mqtt | modbus/meter/pump = ON
  mqtt | modbus/meter/voltage = 230.1
  mqtt | modbus/meter/energy = 1234.567
  mqtt | modbus/meter/temperature = 21.5
```

## Break it

Type these commands while it runs:

| Command | What you see |
|---|---|
| `set voltage 245.5` | The new value, at the next read. The period is 1 second. |
| `device off` | `unavailable`, and `None` as each value. An old value never stays as a present one. |
| `device on` | The values return at the next attempt. The delay between two attempts grows from 1 to 60 seconds. |
| `broker off`, `broker on` | Xila connects again and publishes all the values. After a long interruption, this can take up to 60 seconds. |
| `restart` | Xila starts again. The package and its configuration stay on the disk. |
| `quit`, or Control+C | The end. The program removes the disk and the packages. |

## The configuration

[`configurations/modbus_mqtt.json`](configurations/modbus_mqtt.json) is the file
that the service reads. One register is one line:

```json
{ "name": "voltage", "label": "Voltage", "kind": "input", "address": 0, "type": "f32", "unit": "V", "period": 1 }
```

Copy the file, change the copy and pass it with `--configuration FILE`. The
command `configure` reads it again, but the program still shows the topics of the
first file. An error names the wrong entry, for example `brokker: unknown key`.
The [README of the service](https://github.com/xila-project/applications/blob/main/executables/modbus_mqtt/README.md)
describes each entry.

## Connect a real device

Write the registers of your device in a copy of the configuration. Keep the
address `127.0.0.1` and the ports: the program connects them to your device. On a
board, you write the address of the device there.

```sh
mise run run:demonstration -- modbus_mqtt --configuration "$PWD/meter.json" --device 192.168.1.50:502
```

Add `--broker 192.168.1.10:1883` for your own broker, with `user_name` and
`password` in the entry `broker`. Use a `topic_prefix` or a `name` that no other
device of the broker uses: the demonstration replaces the values of a device with
the same names. The program shows only the topics of the
service. At the end, it removes the retained messages that were not on the broker
before, for example the discovery messages for Home Assistant. After a forced end
(signal 9), they stay. The service has no function that writes to a Modbus device.

## An output and an input

```sh
mise run run:demonstration -- sensor_node
```

This service connects the lines of a board to the broker. Here, the lines are
virtual and a virtual wire connects the output `light` to the input `contact`:

```text
publish xila/demonstration/light/set ON
  mqtt | xila/demonstration/light = ON
  mqtt | xila/demonstration/contact = ON
```

After `broker off`, the light goes off, because the configuration has
`"without_broker": "off"`.

## Limits

- The options `--device` and `--broker` are tested with a simulated device and
  Mosquitto outside the network of the demonstration, not with a real meter.
- Home Assistant is not tested.
- The native example has no one-wire bus, so `sensor_node` shows no temperature.

`mise run test:demonstration` does the steps of both services and checks each
value. After the build, it needs less than 1 minute.
