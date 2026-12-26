# /// script
# requires-python = ">=3.11"
# dependencies = ["amqtt==0.12.2"]
# ///
"""Run a packaged service of Xila on this computer, with an MQTT broker.

    mise run run:demonstration -- modbus_mqtt|sensor_node [--configuration FILE]
        [--device ADDRESS:PORT] [--broker ADDRESS:PORT]
    mise run test:demonstration

This program checks the computer, builds the programs and the packages, and
starts itself again in new namespaces, without root. Xila, the simulated Modbus
device and the broker run there, so no other computer can connect to them, and
their ports are always free. Xila reaches them at 127.0.0.1 (see `network`).

`--device` and `--broker` replace the simulated parts with real ones. The process
outside the namespaces then opens the connections (see `relay`).

With `--check`, the program does each step of the demonstration, compares the
messages of the broker with the expected ones, and ends.
"""

import argparse
import asyncio
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time
from urllib.parse import quote

from amqtt.client import MQTTClient
from amqtt.errors import ConnectError

DIRECTORY = Path(__file__).resolve().parent
REPOSITORY = DIRECTORY.parents[1]
APPLICATIONS = ("modbus_mqtt", "sensor_node")
# The program inside the namespaces reads its parameters from this variable.
INSIDE = "XILA_DEMONSTRATION"
NAMESPACES = ("unshare", "--user", "--map-root-user", "--net", "--mount", "--pid", "--fork", "--mount-proc", "--kill-child")
INTERFACE = "xila0"
BROKER_PORT = 1883
DEVICE_PORT = 5020
# A debug build on a shared computer is slow. A step normally takes seconds.
LIMIT = 60
SIGNALS = (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)


def network():
    """Prepare the TAP interface of the native example in the new namespace.

    Xila has no address in 127.0.0.0/8, so it sends packets for 127.0.0.1 to its
    gateway, which is this side of the interface. With `route_localnet`, Linux
    accepts them. All the servers can then listen on 127.0.0.1 only.
    """
    for command in (
        f"ip tuntap add dev {INTERFACE} mode tap",
        f"ip address add 192.168.69.100/24 dev {INTERFACE}",
        f"ip link set {INTERFACE} up",
        "ip link set lo up",
    ):
        subprocess.run(command.split(), check=True)
    Path(f"/proc/sys/net/ipv4/conf/{INTERFACE}/route_localnet").write_text("1")
    # The native example writes a warning without it.
    Path("/proc/sys/net/ipv4/ip_forward").write_text("1")


def relay(connect):
    """Return a server callback that connects each client to `connect()`."""
    async def copy(reader, writer):
        try:
            while data := await reader.read(4096):
                writer.write(data)
                await writer.drain()
        except ConnectionError:
            pass
        writer.close()

    async def serve(reader, writer):
        try:
            other_reader, other_writer = await connect()
        except OSError as error:
            print(f" relay | {error}", flush=True)
            writer.close()
            return
        await asyncio.gather(copy(reader, other_writer), copy(other_reader, writer))
    return serve


def socket_path(directory, name):
    """A socket in the file system also connects processes of different network
    namespaces. Its path is relative, because its length has a small limit."""
    return os.path.relpath(f"{directory}/{name}")


async def outside(options, application, directory):
    """Start this program again in new namespaces, and connect it to the real servers.

    `unshare` ends all the processes inside when it ends. The process inside also
    ends when the pipe closes. So nothing stays, however this process ends.
    """
    for name in ("device", "broker"):
        if address := getattr(options, name):
            connect = relay(lambda address=address: asyncio.open_connection(*address))
            await asyncio.start_unix_server(connect, socket_path(directory, name))
    control, end = os.pipe()
    process = await asyncio.create_subprocess_exec(
        *NAMESPACES, sys.executable, *sys.argv, pass_fds=[control], start_new_session=True,
        env=os.environ | {INSIDE: json.dumps([application, str(directory), control])},
    )
    os.close(control)
    pipe = os.fdopen(end, "wb")
    loop = asyncio.get_running_loop()

    def stop():
        for number in SIGNALS:
            loop.add_signal_handler(number, process.kill)
        pipe.close()
        # Only a real broker needs time: its retained messages go away.
        loop.call_later(10 if options.broker else 0, process.kill)

    for number in SIGNALS:
        loop.add_signal_handler(number, stop)
    status = await process.wait()
    return status if status >= 0 else 130


async def start_relay(directory, name, port):
    """Relay the connections to 127.0.0.1 in the namespace to the process outside."""
    path = socket_path(directory, name)
    await asyncio.start_server(relay(lambda: asyncio.open_unix_connection(path)), "127.0.0.1", port)


class Process:
    """A program in the background. The terminal shows its messages from the text
    `shown` on, and all of them after a failure."""

    def __init__(self, name, shown=None):
        self.name = name
        self.shown = shown
        self.process = None
        self.lines = []

    async def start(self, *command):
        self.lines.clear()
        self.process = await asyncio.create_subprocess_exec(
            *map(str, command), stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        self.reader = asyncio.create_task(self.read(self.process.stdout))

    async def read(self, stream):
        async for line in stream:
            text = line.decode(errors="replace").rstrip()
            self.lines.append(text)
            if self.shown and self.shown in text:
                print(f"{self.name:>6} | {text[text.index(self.shown):]}", flush=True)

    def show(self):
        for line in self.lines:
            print(f"{self.name:>6} | {line}", flush=True)

    async def message(self, text):
        """Wait for a message with this text."""
        def found():
            if any(text in line for line in self.lines):
                return True
            if self.process.returncode is not None:
                raise SystemExit(f"FAILED: {self.name} ended without the message `{text}`")
            return False
        await until(found, f"{self.name}: {text}")

    async def stop(self):
        if self.process.returncode is None:
            self.process.terminate()
        try:
            await asyncio.wait_for(self.process.wait(), 20)
        except TimeoutError:
            raise SystemExit(f"FAILED: {self.name} did not stop in 20 seconds") from None

    async def kill(self):
        if self.process and self.process.returncode is None:
            self.process.kill()
            await self.process.wait()


async def until(condition, description):
    end = time.monotonic() + LIMIT
    while not condition():
        if time.monotonic() > end:
            raise SystemExit(f"FAILED: no `{description}` in {LIMIT} seconds")
        await asyncio.sleep(0.02)


def own_topics(application, configuration):
    """The topics of the service. A real broker can have many others."""
    prefix = configuration.get("topic_prefix", "modbus") if application == "modbus_mqtt" else "xila"
    names = [entry["name"] for entry in configuration.get("devices", [configuration])]
    return [f"{prefix}/{name}/#" for name in names] + [f"homeassistant/+/{prefix}-{name}/+/config" for name in names]


class Broker:
    """aMQTT, or a relay to a real broker, and a client that shows the messages."""

    def __init__(self, directory, is_real, configuration, topics):
        self.directory = directory
        self.is_real = is_real
        self.topics = topics
        # A real broker can need the user name and the password of the service.
        credentials = [configuration.get(key, "") for key in ("user_name", "password")]
        self.credentials = ":".join(quote(text, safe="") for text in credentials) + "@" if any(credentials) else ""
        self.process = Process("broker")
        self.client = None
        self.messages = []
        self.position = 0
        # The topics that had a retained message at the time of the connection.
        self.retained = set()

    async def start(self):
        if self.is_real:
            await start_relay(self.directory, "broker", BROKER_PORT)
        else:
            file = self.directory / "broker.json"
            file.write_text(json.dumps({
                "listeners": {"default": {"type": "tcp", "bind": f"127.0.0.1:{BROKER_PORT}"}},
                "plugins": {"amqtt.plugins.authentication.AnonymousAuthPlugin": {"allow_anonymous": True}},
            }))
            await self.process.start(shutil.which("amqtt"), "-c", file)
        await until(self.accepts, "a connection to the broker")
        await self.connect()

    def accepts(self):
        if not self.is_real and self.process.process.returncode is not None:
            raise SystemExit("FAILED: the broker ended")
        with socket.socket() as connection:
            return connection.connect_ex(("127.0.0.1", BROKER_PORT)) == 0

    async def connect(self):
        # The keep-alive timer of aMQTT can be late, and the broker then ends a quiet session.
        self.client = MQTTClient(config={"auto_reconnect": False, "keep_alive": 0})
        try:
            async with asyncio.timeout(LIMIT):
                await self.client.connect(f"mqtt://{self.credentials}127.0.0.1:{BROKER_PORT}/")
                await self.client.subscribe([(topic, 0) for topic in self.topics])
        except (ConnectError, TimeoutError) as error:
            raise SystemExit(f"FAILED: the broker does not accept the viewer: {error}") from None
        self.reader = asyncio.create_task(self.read(self.client))

    async def read(self, client):
        while True:
            message = await client.deliver_message()
            if message is None:
                continue
            if message.retain:
                self.retained.add(message.topic)
            payload = message.data.decode(errors="replace")
            self.messages.append((message.topic, payload))
            text = payload if len(payload) < 60 else f"{payload[:57]}..."
            print(f"{'mqtt':>6} | {message.topic} = {text}", flush=True)

    async def stop(self):
        self.reader.cancel()
        await self.process.stop()

    async def clean(self):
        """Remove the retained messages of this demonstration from a real broker."""
        if not self.is_real or not self.client:
            return
        before = set(self.retained)
        step("Remove the retained messages from the broker")
        self.reader.cancel()
        await self.client.disconnect()
        await self.connect()
        await asyncio.sleep(1)
        for topic in self.retained - before:
            await self.client.publish(topic, b"", 1, retain=True)

    async def expect(self, values):
        """Wait for these messages, in any order, since the last command."""
        for message in values.items():
            await until(lambda message=message: message in self.messages[self.position:], " = ".join(message))


class Meter:
    """A simulated Modbus TCP device with the registers of configurations/modbus_mqtt.json."""

    def __init__(self):
        self.server = None
        self.connections = set()
        self.coils = {3: True}
        self.words = {}
        for name, value in {"voltage": 230.1, "energy": 1234.567, "temperature": 21.5}.items():
            self.set(name, value)

    def set(self, name, value):
        if name == "voltage":
            self.words[4, 0], self.words[4, 1] = struct.unpack(">HH", struct.pack(">f", value))
        elif name == "energy":
            number = round(value * 1000)
            self.words[3, 40], self.words[3, 41] = number & 0xFFFF, number >> 16
        elif name == "temperature":
            self.words[3, 100] = round((value + 40) * 10) & 0xFFFF
        elif name == "pump":
            self.coils[3] = bool(value)
        else:
            raise ValueError(f"no register {name}")

    async def start(self):
        if self.server is None:
            self.server = await asyncio.start_server(self.serve, "127.0.0.1", DEVICE_PORT)

    async def stop(self):
        if self.server is not None:
            self.server.close()
            for writer in self.connections:
                writer.transport.abort()
            self.server = None

    async def serve(self, reader, writer):
        self.connections.add(writer)
        try:
            while True:
                transaction, _, length, unit = struct.unpack(">HHHB", await reader.readexactly(7))
                answer = self.answer(await reader.readexactly(length - 1))
                writer.write(struct.pack(">HHHB", transaction, 0, len(answer) + 1, unit) + answer)
                await writer.drain()
        except (asyncio.IncompleteReadError, ConnectionError):
            pass
        finally:
            self.connections.discard(writer)
            writer.close()

    def answer(self, request):
        function, address, count = struct.unpack(">BHH", request[:5])
        addresses = range(address, address + count)
        try:
            if function == 1:
                bits = sum(self.coils[key] << index for index, key in enumerate(addresses))
                data = bits.to_bytes((count + 7) // 8, "little")
            elif function in (3, 4):
                data = b"".join(self.words[function, key].to_bytes(2, "big") for key in addresses)
            else:
                return bytes([function | 0x80, 1])
        except KeyError:
            return bytes([function | 0x80, 2])
        return bytes([function, len(data)]) + data


class Xila:
    """The native example with a new disk, on which the package is installed."""

    def __init__(self, application, artifacts, directory):
        self.artifacts = artifacts
        self.application = application
        self.identifier = "dev.xila." + application.replace("_", "-")
        self.disk = directory / "drive.img"
        self.share = directory / "share"
        self.share.mkdir()
        for name in (f"{application}.xpk", "package.pub"):
            shutil.copy(artifacts / name, self.share)
        self.process = Process("xila", f"{application}: ")

    def run(self, *command):
        """Run one command as root on the disk, while the system is off."""
        subprocess.run([
            self.artifacts / "xila-runtime", "run", "--disk", self.disk, "--seed", self.artifacts / "seed.img",
            "--mount", f"host={self.share},xila=/share,ro", "--", *command,
        ], check=True, timeout=LIMIT)

    async def install(self):
        options = f"install /share/{self.application}.xpk --public-key /share/package.pub --allow-services"
        self.run("/applications/executables/package", *options.split())
        # The first start creates the directory of the configuration.
        await self.start()
        await self.process.message("configuration.json: ")
        await self.process.stop()

    def configure(self, text):
        (self.share / "configuration.json").write_text(text)
        home = f"/users/service.{self.identifier}/applications/{self.identifier}"
        copy = f"cp /share/configuration.json {home}/configuration/configuration.json"
        self.run("/applications/executables/command_line_shell", "-c", copy)

    async def start(self):
        program = self.artifacts / "native_example"
        await self.process.start(program, "--terminal", "--disk-path", self.disk, "--interface-name", INTERFACE)


class Demonstration:
    def __init__(self, options, name, directory):
        self.name = name
        self.directory = directory
        self.path = options.configuration or DIRECTORY / f"configurations/{name}.json"
        self.configuration = self.path.read_text()
        self.options = options
        configuration = json.loads(self.configuration)
        self.broker = Broker(directory, options.broker is not None, configuration["broker"], own_topics(name, configuration))
        self.meter = Meter()
        self.xila = Xila(name, options.artifacts or directory.parent / "build", directory)

    async def start(self):
        step("Install the package and its configuration")
        await self.xila.install()
        self.xila.configure(self.configuration)
        step("Start the broker, the device and Xila")
        await self.broker.start()
        if self.options.device:
            await start_relay(self.directory, "device", DEVICE_PORT)
        elif self.name == "modbus_mqtt":
            await self.meter.start()
        await self.xila.start()

    async def end(self):
        """End the programs at once. Their disk is not needed any more."""
        await self.xila.process.kill()
        await self.broker.clean()
        await self.broker.process.kill()

    async def command(self, words):
        """Do one command of the user."""
        if self.options.device and words[0] in ("set", "device") or self.options.broker and words[0] == "broker":
            raise ValueError("this command changes a simulated part only")
        self.broker.position = len(self.broker.messages)
        match words:
            case ["set", name, value]:
                self.meter.set(name, float(value))
            case ["device", "off"]:
                await self.meter.stop()
            case ["device", "on"]:
                await self.meter.start()
            case ["broker", "off"]:
                await self.broker.stop()
            case ["broker", "on"]:
                if self.broker.process.process.returncode is not None:
                    await self.broker.start()
            case ["publish", topic, payload]:
                await self.broker.client.publish(topic, payload.encode(), 0)
            case ["restart" | "configure" as name]:
                await self.xila.process.stop()
                if name == "configure":
                    self.xila.configure(self.path.read_text())
                await self.xila.start()
            case _:
                raise ValueError("unknown command")

    async def check_modbus_mqtt(self):
        values = {"availability": "available", "voltage": "230.1", "energy": "1234.567", "temperature": "21.5", "pump": "ON"}
        values = {f"modbus/meter/{name}": value for name, value in values.items()}
        await self.broker.expect(values)
        step("The voltage changes")
        await self.command(["set", "voltage", "245.5"])
        await self.broker.expect({"modbus/meter/voltage": "245.5"})
        values["modbus/meter/voltage"] = "245.5"
        step("The device goes off, and returns")
        await self.command(["device", "off"])
        await self.broker.expect(dict.fromkeys(values, "None") | {"modbus/meter/availability": "unavailable"})
        await self.command(["device", "on"])
        await self.broker.expect(values)
        await self.check_restarts(values)

    async def check_sensor_node(self):
        def states(state):
            return {"xila/demonstration/light": state, "xila/demonstration/contact": state}
        start = {"xila/demonstration/availability": "online"} | states("OFF")
        await self.broker.expect(start)
        step("A command switches the output. A virtual wire connects it to the input")
        await self.command(["publish", "xila/demonstration/light/set", "ON"])
        await self.broker.expect(states("ON"))
        # The configuration switches the light off without a broker.
        await self.check_restarts(start)

    async def check_restarts(self, values):
        step("The broker goes off, and returns")
        await self.command(["broker", "off"])
        await self.xila.process.message(f"{self.name}: broker 127.0.0.1: ")
        await self.command(["broker", "on"])
        await self.broker.expect(values)
        step("Xila restarts")
        await self.command(["restart"])
        await self.broker.expect(values)
        step("The configuration has a wrong entry")
        await self.xila.process.stop()
        self.xila.configure(self.configuration.replace('"broker"', '"brokker"', 1))
        await self.xila.start()
        await self.xila.process.message("brokker: ")
        step("The configuration is correct again")
        await self.command(["configure"])
        await self.broker.expect(values)


def step(text):
    print(f"\n== {text}", flush=True)


COMMANDS = """Commands:
  set voltage|energy|temperature|pump VALUE   change a register of the simulated device
  device off|on                               stop or start the simulated device
  broker off|on                               stop or start the broker
  publish TOPIC PAYLOAD                       send a message, for example to an output
  configure                                   read the configuration file again
  restart                                     restart Xila
  quit
"""


async def input_lines():
    """The lines of the standard input. A thread that reads them would keep this
    program alive until the next line."""
    loop = asyncio.get_running_loop()
    parts = asyncio.Queue()

    def read():
        try:
            data = os.read(0, 4096)
        except OSError:  # The terminal closed.
            data = b""
        if not data:
            loop.remove_reader(0)
        parts.put_nowait(data)

    loop.add_reader(0, read)
    rest = b""
    while data := await parts.get():
        *lines, rest = (rest + data).split(b"\n")
        for line in lines:
            yield line.decode(errors="replace")


async def inside(options, application, directory, control):
    """Run the demonstration of one service in the namespaces."""
    loop = asyncio.get_running_loop()
    task = asyncio.current_task()

    def cancel():
        loop.remove_reader(control)
        task.cancel()

    loop.add_reader(control, cancel)
    demonstration = Demonstration(options, application, Path(directory))
    begin = time.monotonic()
    try:
        await demonstration.start()
        if options.check:
            await getattr(demonstration, f"check_{application}")()
            step(f"PASSED: {application} in {time.monotonic() - begin:.0f} seconds")
            return
        print(COMMANDS, flush=True)
        async for line in input_lines():
            words = line.split()
            if words == ["quit"]:
                break
            try:
                if words:
                    await demonstration.command(words)
            except ValueError as error:
                print(f"{error}\n{COMMANDS}", flush=True)
    except SystemExit:
        for process in (demonstration.broker.process, demonstration.xila.process):
            process.show()
        raise
    finally:
        await demonstration.end()


def server(text):
    """Read `ADDRESS:PORT`, and check that something listens there."""
    host, _, port = text.rpartition(":")
    try:
        if INSIDE not in os.environ:
            socket.create_connection((host, port), 5).close()
    except OSError as error:
        raise argparse.ArgumentTypeError(f"cannot connect to {text} (ADDRESS:PORT): {error}") from None
    return host, port


def check_computer():
    """Find the reasons that stop the demonstration before the long build."""
    if not os.access("/dev/net/tun", os.R_OK | os.W_OK):
        sys.exit("The demonstration needs /dev/net/tun. Load it with `sudo modprobe tun`.")
    if not shutil.which("ip") or not shutil.which("unshare"):
        sys.exit("The demonstration needs the programs of the packages iproute2 and util-linux.")
    result = subprocess.run([*NAMESPACES, "ip", "link", "set", "lo", "up"], check=False, stderr=subprocess.PIPE, text=True)
    if result.returncode:
        sys.exit(
            f"{result.stderr}This computer does not permit namespaces without root. On Ubuntu 24.04 and later,\n"
            "this command permits them for all programs until the next restart:\n"
            "  sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0"
        )


def build(directory):
    """Build in a new session, whose processes all end when a signal ends this program."""
    process = subprocess.Popen([DIRECTORY / "build.sh", directory], stdin=subprocess.DEVNULL, start_new_session=True)
    try:
        if process.wait():
            sys.exit("The build failed.")
    finally:
        if process.returncode is None:
            os.killpg(process.pid, signal.SIGTERM)
            process.wait()
    (directory / "package.seed").unlink()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("application", choices=APPLICATIONS, nargs="?", help="not necessary with --check")
    parser.add_argument("--artifacts", type=Path, help="use the programs in this directory, without a build")
    parser.add_argument("--configuration", type=Path)
    parser.add_argument("--check", action="store_true")
    parser.add_argument("--device", metavar="ADDRESS:PORT", type=server)
    parser.add_argument("--broker", metavar="ADDRESS:PORT", type=server)
    options = parser.parse_args()
    if INSIDE in os.environ:
        application, directory, control = json.loads(os.environ[INSIDE])
        network()
        try:
            asyncio.run(inside(options, application, directory, control))
        except asyncio.CancelledError:
            sys.exit(130)
        return
    if options.check and (options.device or options.broker or options.configuration):
        parser.error("--check uses its own configuration, device and broker")
    if not options.application and not options.check:
        parser.error(f"give the name of a service: {' or '.join(APPLICATIONS)}")
    applications = [options.application] if options.application else APPLICATIONS
    try:
        path = options.configuration or DIRECTORY / f"configurations/{applications[0]}.json"
        configuration = json.loads(path.read_text())
        own_topics(applications[0], configuration), configuration["broker"]
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.error(f"{path}: {type(error).__name__}: {error}")
    check_computer()

    # The directory goes away also after these signals.
    for number in SIGNALS:
        signal.signal(number, lambda *_: sys.exit(130))
    parent = REPOSITORY / "target/demonstration"
    parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=parent, prefix="run-") as directory:
        try:
            if not options.artifacts:
                build(Path(directory, "build"))
            for application in applications:
                work = Path(directory, application)
                work.mkdir()
                if status := asyncio.run(outside(options, application, work)):
                    sys.exit(status)
        finally:
            # A second signal must not stop the removal of the directory.
            for number in SIGNALS:
                signal.signal(number, signal.SIG_IGN)


if __name__ == "__main__":
    main()
