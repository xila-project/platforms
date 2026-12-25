#!/usr/bin/env python3
"""Start the desktop archive on Windows or macOS and use it like a person.

The test makes the first account, uses a WebAssembly application, writes a file,
closes the window, starts Xila again and reads the file. It writes screenshots of
the real desktop. Usage:

    desktop_start.py <directory of the archive> <xila-debug program> <output directory>
"""
import json
from pathlib import Path
import subprocess
import sys
import time

import desktop_host

RESOLUTION = (800, 600)
DENSE_RESOLUTION = (800, 480)
USER, PASSWORD, CONTENT = "alice", "desktop-test-1", "kept-after-restart"
NOTE = f"/users/{USER}/note.txt"
SUFFIX = ".exe" if sys.platform == "win32" else ""


class Session:
    """One run of Xila with its window."""

    def __init__(self, directory: Path, client: Path, output: Path, *options: str):
        self.client, self.output = client, output
        self.log = output / f"xila-{len(list(output.glob('xila-*.log'))) + 1}.log"
        # Without options, the program uses the seed image and the disk beside it.
        self.process = subprocess.Popen(
            [directory / f"native_example{SUFFIX}", "--debug-transport", *options],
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

    def command(self, text: str) -> None:
        """Type a command in Terminal, which drops the text that comes before the prompt."""
        self.type(text)
        self.host.key(self.host.ENTER)
        time.sleep(2)

    def read_note(self) -> None:
        self.command(f"cat {NOTE}")
        if f"\\n{CONTENT}\\n" not in json.dumps(self.debug("ui-tree")):
            raise SystemExit(f"Terminal does not show the text of {NOTE}")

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

    for _ in range(3):
        session.command("ls /applications/executables")
    before = session.debug("ui-tree")
    session.host.move(RESOLUTION[0] // 2, RESOLUTION[1] // 2)
    session.host.wheel(5)
    time.sleep(1)
    session.screenshot("4-terminal-after-wheel")
    if [element["bounds"] for element in before["elements"]] == [
        element["bounds"] for element in session.debug("ui-tree")["elements"]
    ]:
        raise SystemExit("the wheel did not move the text")
    session.show_desk()

    session.host.minimize(True)
    time.sleep(3)
    if session.debug("resolution") is None:
        raise SystemExit("Xila does not run while its window is minimized")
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
    session.fill("User name", USER)
    session.wait_for("the user name", lambda: session.find(USER))
    session.screenshot("7-dense-display")


def main() -> None:
    directory, client, output = (Path(value).resolve() for value in sys.argv[1:])
    client = client.with_suffix(SUFFIX)
    output.mkdir(parents=True, exist_ok=True)
    for run in (first_run, second_run, dense_run):
        options = []
        if run is dense_run:
            if not desktop_host.use_dense_display():
                print("This computer has no dense display mode for the test.")
                break
            time.sleep(5)
            options = ["--resolution", "x".join(map(str, DENSE_RESOLUTION))]
        session = Session(directory, client, output, *options)
        try:
            session.connect()
            run(session)
            session.close()
        except BaseException:
            session.record_failure()
            session.process.kill()
            print(session.log.read_text(encoding="utf-8", errors="replace"))
            raise
    print("The start test passed.")


if __name__ == "__main__":
    main()
