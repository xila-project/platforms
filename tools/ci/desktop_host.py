"""Mouse, keyboard and screen of a Windows or macOS computer.

`desktop_start.py` uses this module to operate the window of Xila like a user:
the events go through the operating system and not through the Debug application.
Positions are in Xila pixels from the top left corner of the window content.
"""
import ctypes
from pathlib import Path
import subprocess
import sys
import time


class Windows:
    ENTER, TAB, ESCAPE = 0x0D, 0x09, 0x1B

    def __init__(self, process: int, resolution: tuple[int, int]):
        self.user = ctypes.WinDLL("user32", use_last_error=True)
        self.user.FindWindowW.restype = ctypes.c_void_p
        # Without this call, Windows gives scaled positions on a dense display.
        self.user.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
        self.window = ctypes.c_void_p(self.user.FindWindowW(None, "Xila"))
        if not self.window.value:
            raise RuntimeError("the window of Xila does not exist")
        self.width = resolution[0]
        # The task bar and other windows can hide Xila. Keep its size, move it to
        # the top left corner and keep it in front of the other windows.
        self.user.SetWindowPos(self.window, ctypes.c_void_p(-1), 0, 0, 0, 0, 0x1)
        self.user.SetForegroundWindow(self.window)

    def origin(self) -> tuple[int, int, float]:
        corner = (ctypes.c_long * 2)()
        size = (ctypes.c_long * 4)()
        self.user.ClientToScreen(self.window, corner)
        self.user.GetClientRect(self.window, size)
        return corner[0], corner[1], size[2] / self.width

    def factor(self) -> float:  # Display pixels on one side of an Xila pixel.
        return self.origin()[2]

    def move(self, x: int, y: int) -> None:
        left, top, factor = self.origin()
        self.user.SetCursorPos(int(left + x * factor), int(top + y * factor))

    def button(self, pressed: bool) -> None:
        self.user.mouse_event(0x2 if pressed else 0x4, 0, 0, 0, 0)

    def wheel(self, steps: int) -> None:
        self.user.mouse_event(0x800, 0, 0, steps * 120, 0)

    def key(self, code: int, *modifiers: int) -> None:
        for modifier in modifiers:
            self.user.keybd_event(modifier, 0, 0, 0)
        self.user.keybd_event(code, 0, 0, 0)
        self.user.keybd_event(code, 0, 2, 0)
        for modifier in modifiers:
            self.user.keybd_event(modifier, 0, 2, 0)

    def character(self, character: str) -> None:
        code = self.user.VkKeyScanW(ctypes.c_wchar(character))
        self.key(code & 0xFF, *([0x10] if code & 0x100 else []))

    def minimize(self, minimized: bool) -> None:
        self.user.ShowWindow(self.window, 6 if minimized else 9)

    def close(self) -> None:
        """Close the window with Alt+F4."""
        self.key(0x73, 0x12)


class Point(ctypes.Structure):
    _fields_ = [("x", ctypes.c_double), ("y", ctypes.c_double)]


class MacOS:
    ENTER, TAB, ESCAPE = 36, 48, 53
    COMMAND = 1 << 20

    def __init__(self, process: int, resolution: tuple[int, int]):
        self.graphics = ctypes.CDLL(
            "/System/Library/Frameworks/ApplicationServices.framework/ApplicationServices"
        )
        pointer = ctypes.c_void_p
        for name, arguments in (
            ("CGEventCreateMouseEvent", [pointer, ctypes.c_uint32, Point, ctypes.c_uint32]),
            ("CGEventCreateKeyboardEvent", [pointer, ctypes.c_uint16, ctypes.c_bool]),
            ("CGEventCreateScrollWheelEvent2", [pointer] + [ctypes.c_uint32] * 2 + [ctypes.c_int32] * 3),
            ("CGDisplayCopyDisplayMode", [ctypes.c_uint32]),
            ("CGDisplayModeGetWidth", [pointer]),
            ("CGDisplayModeGetPixelWidth", [pointer]),
        ):
            function = getattr(self.graphics, name)
            function.argtypes, function.restype = arguments, pointer  # A size has the same width.
        self.graphics.CGEventPost.argtypes = [ctypes.c_uint32, pointer]
        self.graphics.CGEventSetFlags.argtypes = [pointer, ctypes.c_uint64]
        self.graphics.CGEventKeyboardSetUnicodeString.argtypes = [pointer, ctypes.c_ulong, pointer]
        self.process, (self.width, self.height) = process, resolution
        self.position = Point(0, 0)
        self.pressed = False
        self.ask("set frontmost to true")

    def ask(self, command: str) -> str:
        script = (
            f'tell application "System Events" to tell '
            f"(first process whose unix id is {self.process}) to {command}"
        )
        return subprocess.run(
            ["osascript", "-e", script], check=True, capture_output=True, text=True, timeout=30
        ).stdout

    def factor(self) -> float:  # Display pixels on one side of an Xila pixel.
        mode = self.graphics.CGDisplayCopyDisplayMode(self.graphics.CGMainDisplayID())
        scale = self.graphics.CGDisplayModeGetPixelWidth(mode) / self.graphics.CGDisplayModeGetWidth(mode)
        return int(self.ask("get size of window 1").split(",")[0]) * scale / self.width

    def post(self, event) -> None:
        self.graphics.CGEventPost(0, event)
        time.sleep(0.02)

    def mouse(self, kind: int) -> None:
        self.post(self.graphics.CGEventCreateMouseEvent(None, kind, self.position, 0))

    def move(self, x: int, y: int) -> None:
        answer = self.ask("get {position, size} of window 1")
        left, top, _, height = (int(value) for value in answer.replace(",", " ").split())
        # The title bar is above the content, which has one point for each Xila pixel.
        self.position = Point(left + x, top + height - self.height + y)
        self.mouse(6 if self.pressed else 5)

    def button(self, pressed: bool) -> None:
        self.pressed = pressed
        self.mouse(1 if pressed else 2)

    def wheel(self, steps: int) -> None:
        self.post(self.graphics.CGEventCreateScrollWheelEvent2(None, 1, 1, steps, 0, 0))

    def key(self, code: int, flags: int = 0, text: str = "") -> None:
        for pressed in (True, False):
            event = self.graphics.CGEventCreateKeyboardEvent(None, code, pressed)
            self.graphics.CGEventSetFlags(event, flags)
            if text:
                units = ctypes.create_unicode_buffer(text).value.encode("utf-16-le")
                self.graphics.CGEventKeyboardSetUnicodeString(event, len(units) // 2, units)
            self.post(event)

    def character(self, character: str) -> None:
        self.key(0, 0, character)

    def minimize(self, minimized: bool) -> None:
        value = str(minimized).lower()
        self.ask(f'set value of attribute "AXMinimized" of window 1 to {value}')

    def close(self) -> None:
        """Close the window with Command+Q."""
        self.key(12, self.COMMAND)


def use_dense_display() -> bool:
    """Select a display mode with a high density. macOS restores its mode after this process."""
    if sys.platform == "win32":
        user = ctypes.WinDLL("user32")
        mode = (ctypes.c_byte * 220)()  # DEVMODEW
        ctypes.c_uint16.from_buffer(mode, 68).value = len(mode)
        index = 0
        while user.EnumDisplaySettingsW(None, index, mode):
            size = (ctypes.c_uint32 * 2).from_buffer(mode, 172)
            if tuple(size) == (1920, 1080):
                # 0x9F changes the scale of the display: 4 steps above the default.
                return user.ChangeDisplaySettingsW(mode, 0) == 0 and bool(
                    user.SystemParametersInfoW(0x9F, 4, None, 1)
                )
            index += 1
        return False
    frameworks = "/System/Library/Frameworks/"
    graphics = ctypes.CDLL(f"{frameworks}ApplicationServices.framework/ApplicationServices")
    foundation = ctypes.CDLL(f"{frameworks}CoreFoundation.framework/CoreFoundation")
    pointer = ctypes.c_void_p
    foundation.CFDictionaryCreate.restype = pointer
    foundation.CFDictionaryCreate.argtypes = [pointer] * 3 + [ctypes.c_long] + [pointer] * 2
    foundation.CFArrayGetCount.argtypes = [pointer]
    foundation.CFArrayGetValueAtIndex.restype = pointer
    foundation.CFArrayGetValueAtIndex.argtypes = [pointer, ctypes.c_long]
    graphics.CGDisplayCopyAllDisplayModes.restype = pointer
    graphics.CGDisplayCopyAllDisplayModes.argtypes = [ctypes.c_uint32, pointer]
    graphics.CGDisplaySetDisplayMode.argtypes = [ctypes.c_uint32, pointer, pointer]
    for name in ("CGDisplayModeGetWidth", "CGDisplayModeGetHeight", "CGDisplayModeGetPixelWidth"):
        getattr(graphics, name).argtypes = [pointer]
        getattr(graphics, name).restype = ctypes.c_size_t
    key = (pointer * 1)(pointer.in_dll(graphics, "kCGDisplayShowDuplicateLowResolutionModes").value)
    value = (pointer * 1)(pointer.in_dll(foundation, "kCFBooleanTrue").value)
    options = foundation.CFDictionaryCreate(None, key, value, 1, None, None)
    display = graphics.CGMainDisplayID()
    modes = graphics.CGDisplayCopyAllDisplayModes(display, options)
    for index in range(foundation.CFArrayGetCount(modes)):
        mode = foundation.CFArrayGetValueAtIndex(modes, index)
        width = graphics.CGDisplayModeGetWidth(mode)
        if (
            graphics.CGDisplayModeGetPixelWidth(mode) == 2 * width
            and width >= 1000
            and graphics.CGDisplayModeGetHeight(mode) >= 600
        ):
            return graphics.CGDisplaySetDisplayMode(display, mode, None) == 0
    return False


def screenshot(path: Path) -> None:
    """Write a screenshot of the full desktop."""
    if sys.platform == "darwin":
        subprocess.run(["screencapture", "-x", str(path)], check=True, timeout=30)
        return
    script = (
        # Without this call, the image has only a part of a dense display.
        "$u = Add-Type -PassThru -Name User -MemberDefinition '[DllImport(\"user32.dll\")]"
        " public static extern bool SetProcessDpiAwarenessContext(IntPtr context);';"
        "[void]$u::SetProcessDpiAwarenessContext([IntPtr](-4));"
        "Add-Type -AssemblyName System.Windows.Forms, System.Drawing;"
        "$a = [System.Windows.Forms.SystemInformation]::VirtualScreen;"
        "$b = New-Object System.Drawing.Bitmap $a.Width, $a.Height;"
        "$g = [System.Drawing.Graphics]::FromImage($b);"
        "$g.CopyFromScreen($a.Location, [System.Drawing.Point]::Empty, $a.Size);"
        f"$b.Save('{path}', [System.Drawing.Imaging.ImageFormat]::Png)"
    )
    subprocess.run(["powershell", "-NoProfile", "-Command", script], check=True)


def connect(process: int, resolution: tuple[int, int]):
    return {"win32": Windows, "darwin": MacOS}[sys.platform](process, resolution)
