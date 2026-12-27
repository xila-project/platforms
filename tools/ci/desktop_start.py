#!/usr/bin/env python3
"""Extract the desktop archive on Windows or macOS and use Xila like a person.

The test makes the first account, uses a WebAssembly application, writes a file,
closes the window, starts Xila again and reads the file. It writes screenshots of
the real desktop. Usage:

    desktop_start.py <directory with the archive> <xila-debug program> <output directory>
"""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

import desktop_host

RESOLUTION = (800, 600)
DENSE_RESOLUTION = (800, 480)
USER, PASSWORD, CONTENT = "alice", "desktop-test-1", "kept-after-restart"
NOTE = f"/users/{USER}/note.txt"
LIST = "ls /applications/executables"
CLEAR = "\uf2ed"  # The name of the button of Terminal that removes the earlier lines.
SUFFIX = ".exe" if sys.platform == "win32" else ""


def height(element: dict) -> int:
    return element["bounds"][3] - element["bounds"][1] if element else 0


class Session:
    """One run of Xila with its window."""

    def __init__(self, program: Path, directory: Path, client: Path, output: Path, *options: str):
        self.client, self.output = client, output
        self.log = output / f"xila-{len(list(output.glob('xila-*.log'))) + 1}.log"
        # Without options, the program uses the seed image and the disk beside it.
        self.process = subprocess.Popen(
            [program, "--debug-transport", *options],
            cwd=directory,
            stdin=subprocess.DEVNULL,
            stdout=self.log.open("wb"),
            stderr=subprocess.STDOUT,
        )

    def connect(self) -> None:
        size = self.wait_for("the Debug application", lambda: self.debug("resolution"))
        print("resolution", size)
        self.host = desktop_host.connect(self.process.pid, (size["width"], size["height"]))

    def debug(self, *arguments: str) -> dict | None:
        result = subprocess.run(
            [self.client, "--timeout-ms", "5000", *arguments], capture_output=True, text=True, encoding="utf-8"
        )
        return json.loads(result.stdout)["result"] if result.returncode == 0 else None

    def wait_for(self, what: str, condition, seconds: float = 120):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if self.process.poll() is not None:
                break
            if value := condition():
                return value
            time.sleep(0.2)
        raise SystemExit(f"{what} did not appear (exit status {self.process.poll()})")

    def find(self, text: str, role: str | None = None) -> dict | None:
        """Return the visible element with this name or text. The last one is on top."""
        tree = self.debug("ui-tree") or {"elements": []}
        for element in reversed(tree["elements"]):
            if (
                element["visible"]
                and element["clipped_bounds"]
                and text in (element["name"], element["text"])
                and role in (None, element["role"], element["semantic_role"])
            ):
                return element
        return None

    def press(self, x: int, y: int) -> None:
        self.host.move(x, y)
        time.sleep(0.1)
        self.host.button(True)
        time.sleep(0.1)
        self.host.button(False)
        time.sleep(0.5)

    def click(self, text: str, role: str | None = None) -> None:
        element = self.wait_for(f"the element {text!r}", lambda: self.find(text, role))
        left, top, right, bottom = element["clipped_bounds"]
        self.press((left + right) // 2, (top + bottom) // 2)

    def show_desk(self) -> None:
        """Press the bar at the bottom of the screen."""
        self.press(RESOLUTION[0] // 2, RESOLUTION[1] - 8)
        time.sleep(1)

    def type(self, text: str) -> None:
        for character in text:
            self.host.character(character)
            time.sleep(0.03)

    def terminal(self) -> dict | None:
        """Return the label of Terminal with the commands and their output."""
        for element in (self.debug("ui-tree") or {"elements": []})["elements"]:
            if element["role"] == "lv_label" and f"{USER}@" in (element["text"] or ""):
                return element

    def prompt(self, what: str, condition=lambda text: True) -> int:
        """Wait until the output ends with a prompt and return its height. Short outputs only:
        the interface tree holds only the first 512 bytes of a text."""
        def shown():
            output = self.terminal()
            if output and output["text"].endswith("$ ") and condition(output["text"]):
                return height(output)

        return self.wait_for(what, shown)

    def enter(self, text: str) -> None:
        self.type(text)
        self.host.key(self.host.ENTER)

    def command(self, text: str, expected: str = "") -> int:
        """Run a command in an empty output. Return the height that it adds."""
        self.prompt("the prompt")  # Terminal drops the text that comes before it.
        self.click(CLEAR, "button")
        empty = self.prompt("the empty output", lambda output: "\n" not in output)
        self.enter(text)
        # The first new line tells that the command went to the shell.
        return self.prompt(f"the end of {text!r}", lambda output: f"\n{expected}" in output) - empty

    def read_note(self) -> None:
        self.command(f"cat {NOTE}", f"{CONTENT}\n")

    def stable_terminal(self) -> dict:
        """Return the output after two reads with the same position."""
        reads = [None]

        def stable():
            reads.append(self.terminal())
            return reads[-1] if all(reads[-2:]) and reads[-1]["bounds"] == reads[-2]["bounds"] else None

        return self.wait_for("a stable output", stable)

    def screenshot(self, name: str) -> None:
        time.sleep(1)  # The interface tree changes before the screen.
        desktop_host.screenshot(self.output / f"{name}-desktop.png")
        if self.debug("screenshot", str(self.output / f"{name}-xila.png")) is None:
            print(f"the Debug application gave no screenshot for {name}")

    def fill(self, field: str, text: str) -> None:
        self.click(field, "textbox")
        self.type(text)

    def record_failure(self) -> None:
        """Keep the screen and the interface tree. Xila can be stopped already."""
        (self.output / "failure-tree.json").write_text(json.dumps(self.debug("ui-tree"), indent=1))
        self.screenshot("failure")

    def close(self) -> None:
        self.host.close()
        status = self.process.wait(timeout=30)
        if status != 0:
            raise SystemExit(f"Xila ended with the status {status}")


def first_run(session: Session) -> None:
    session.wait_for("the first login", lambda: session.find("New password", "textbox"))
    session.fill("User name", USER)
    session.fill("New password", PASSWORD)
    session.fill("Confirm the new password", PASSWORD)
    session.screenshot("1-first-login")
    session.click("Create account")
    session.click("Skip")
    session.wait_for("the desk", lambda: session.find("Calculator"))
    session.screenshot("2-desk")

    session.click("Terminal")
    session.wait_for("the Terminal application", lambda: session.find("Enter your command ...", "textbox"))
    session.command(f"echo {CONTENT} > {NOTE}")
    session.read_note()
    session.screenshot("3-terminal")

    # More lines than the window shows. The interface tree does not hold the
    # text of so many lines: wait for the height of one more list each time.
    added = session.command(LIST)
    for _ in range(2):
        before = height(session.stable_terminal())
        session.enter(LIST)
        session.wait_for("one more list", lambda: height(session.terminal()) >= before + added)
    top = session.stable_terminal()["bounds"][1]
    # Click first: Windows can give a wheel step to Xila before the movement of the pointer.
    session.press(RESOLUTION[0] // 2, RESOLUTION[1] // 2)
    session.host.wheel(5)  # Away from the user: the output moves down and stays there.
    session.wait_for("the earlier lines", lambda: session.stable_terminal()["bounds"][1] > top, 30)
    session.screenshot("4-terminal-after-wheel")
    session.show_desk()

    session.host.minimize(True)
    time.sleep(3)
    session.wait_for("an answer of the minimized Xila", lambda: session.debug("resolution"), 30)
    session.host.minimize(False)
    time.sleep(1)

    # The interface tree has a limit of 64 KiB. This application has many keys:
    # it comes last, and the keys after "7" are not in the tree.
    session.click("Calculator")
    for _ in range(3):
        session.click("7")
    session.wait_for("the number in the Calculator", lambda: session.find("777"))
    session.screenshot("5-calculator")


def second_run(session: Session) -> None:
    session.wait_for("the login", lambda: session.find("Password", "textbox"))
    session.fill("User name", USER)
    session.fill("Password", PASSWORD)
    session.click("Login")
    session.click("Terminal")
    session.wait_for("the Terminal application", lambda: session.find("Enter your command ...", "textbox"))
    session.read_note()
    session.screenshot("6-after-restart")


def dense_run(session: Session) -> None:
    session.wait_for("the login", lambda: session.find("Password", "textbox"))
    factor = session.host.factor()
    if abs(factor - 2) > 0.05:
        raise SystemExit(f"one Xila pixel uses {factor} display pixels and not 2")
    session.fill("User name", USER)
    session.wait_for("the user name", lambda: session.find(USER))
    session.screenshot("7-dense-display")


def main() -> None:
    release, client, output = (Path(value).resolve() for value in sys.argv[1:])
    client = client.with_suffix(SUFFIX)
    output.mkdir(parents=True, exist_ok=True)
    [archive] = [path for path in release.iterdir() if path.name.endswith((".zip", ".tar.gz"))]
    # Use what a user gets: the files of the archive, in a new directory.
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as extracted:
        shutil.unpack_archive(archive, extracted)
        [directory] = Path(extracted).iterdir()
        for run in (first_run, second_run, dense_run):
            start(run, directory, client, output)
    print("The start test passed.")


def start(run, directory: Path, client: Path, output: Path) -> None:
    program, start_directory = directory / f"native_example{SUFFIX}", directory
    if run is first_run and sys.platform == "darwin":
        # Finder starts this script in another directory.
        program, start_directory = directory / "start.command", output
    options = []
    if run is dense_run:
        if not desktop_host.use_dense_display():
            if sys.platform == "win32":
                raise SystemExit("this computer has no dense display mode for the test")
            print("This computer has no dense display mode for the test.")
            return
        time.sleep(5)
        options = ["--resolution", "x".join(map(str, DENSE_RESOLUTION))]
    session = Session(program, start_directory, client, output, *options)
    try:
        session.connect()
        run(session)
        session.close()
    except BaseException:
        try:
            session.record_failure()
        finally:
            session.process.kill()
            print(session.log.read_text(encoding="utf-8", errors="replace"))
        raise


if __name__ == "__main__":
    main()
