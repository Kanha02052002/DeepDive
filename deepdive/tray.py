"""The tray icon and the talk shortcut, straight on the Windows API."""

from __future__ import annotations

import ctypes
import struct
import tempfile
import threading
from ctypes import wintypes as w
from pathlib import Path

user32 = ctypes.WinDLL("user32", use_last_error=True)
shell32 = ctypes.WinDLL("shell32", use_last_error=True)
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)

LRESULT = ctypes.c_ssize_t
WNDPROC = ctypes.WINFUNCTYPE(LRESULT, w.HWND, w.UINT, w.WPARAM, w.LPARAM)
WM_TRAY, WM_ICON, WM_HOTKEY = 0x8001, 0x8002, 0x0312
WM_LBUTTONUP, WM_RBUTTONUP, WM_CLOSE, WM_DESTROY = 0x0202, 0x0205, 0x0010, 0x0002
CTRL_SHIFT_ONCE, VK_SPACE = 0x0002 | 0x0004 | 0x4000, 0x20


class WNDCLASS(ctypes.Structure):
    _fields_ = [("style", w.UINT), ("proc", WNDPROC), ("cls", ctypes.c_int), ("wnd", ctypes.c_int), ("inst", w.HINSTANCE),
                ("icon", w.HICON), ("cursor", w.HANDLE), ("back", w.HBRUSH), ("menu", w.LPCWSTR), ("name", w.LPCWSTR)]  # fmt: skip


class NOTIFYICON(ctypes.Structure):
    _fields_ = [("size", w.DWORD), ("hwnd", w.HWND), ("id", w.UINT), ("flags", w.UINT), ("msg", w.UINT), ("icon", w.HICON),
                ("tip", w.WCHAR * 128), ("state", w.DWORD), ("mask", w.DWORD), ("info", w.WCHAR * 256), ("version", w.UINT),
                ("title", w.WCHAR * 64), ("info_flags", w.DWORD), ("guid", ctypes.c_byte * 16), ("balloon", w.HICON)]  # fmt: skip


user32.DefWindowProcW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
user32.DefWindowProcW.restype = LRESULT
user32.CreateWindowExW.argtypes = [w.DWORD, w.LPCWSTR, w.LPCWSTR, w.DWORD, *[ctypes.c_int] * 4, w.HWND, w.HMENU, w.HINSTANCE, w.LPVOID]
user32.CreateWindowExW.restype = w.HWND
user32.LoadImageW.argtypes = [w.HINSTANCE, w.LPCWSTR, w.UINT, ctypes.c_int, ctypes.c_int, w.UINT]
user32.LoadImageW.restype = w.HANDLE
user32.PostMessageW.argtypes = [w.HWND, w.UINT, w.WPARAM, w.LPARAM]
user32.CreatePopupMenu.restype = w.HMENU
user32.AppendMenuW.argtypes = [w.HMENU, w.UINT, ctypes.c_size_t, w.LPCWSTR]
user32.TrackPopupMenu.argtypes = [w.HMENU, w.UINT, ctypes.c_int, ctypes.c_int, ctypes.c_int, w.HWND, w.LPVOID]
user32.DestroyMenu.argtypes = [w.HMENU]
user32.SetForegroundWindow.argtypes = [w.HWND]
user32.DestroyWindow.argtypes = [w.HWND]
user32.RegisterHotKey.argtypes = [w.HWND, ctypes.c_int, w.UINT, w.UINT]
user32.UnregisterHotKey.argtypes = [w.HWND, ctypes.c_int]
shell32.Shell_NotifyIconW.argtypes = [w.DWORD, ctypes.POINTER(NOTIFYICON)]
kernel32.GetModuleHandleW.argtypes = [w.LPCWSTR]
kernel32.GetModuleHandleW.restype = w.HMODULE


def draw_icon(colour: str, size: int = 32) -> bytes:
    """An .ico: three depth lines that shorten as they go down, in one colour."""
    r, g, b = (int(colour[i : i + 2], 16) for i in (1, 3, 5))
    rows = []
    for y in range(size):
        row = b""
        for x in range(size):
            band = next((i for i, top in enumerate((5, 13, 21)) if top <= y < top + 5), None)
            half = (14, 9.5, 5)[band] if band is not None else -1
            row += struct.pack("4B", b, g, r, 255) if abs(x - 15.5) <= half else b"\0\0\0\0"
        rows.append(row)
    pixels = b"".join(reversed(rows)) + b"\0" * (size * size // 8)
    head = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, len(pixels), 0, 0, 0, 0)
    return struct.pack("<3H4B2H2I", 0, 1, 1, size, size, 0, 0, 1, 32, len(head) + len(pixels), 22) + head + pixels


class Tray:
    """Calls `on` with "show", "quit" or "talk", from its own thread."""

    def __init__(self, on, colours: dict[str, str], tip: str = "DeepDive") -> None:
        self.on, self.tip = on, tip
        self.shortcut_ok = False
        self.hwnd = None
        self._names = list(colours)
        with tempfile.TemporaryDirectory() as d:
            self._icons = []
            for name, colour in colours.items():
                f = Path(d) / f"{name}.ico"
                f.write_bytes(draw_icon(colour))
                self._icons.append(user32.LoadImageW(None, str(f), 1, 0, 0, 0x10 | 0x40))  # from file, default size
        self._ready = threading.Event()
        self._thread = threading.Thread(target=self._run, daemon=True)
        self._thread.start()
        self._ready.wait(5)

    def state(self, name: str) -> None:
        user32.PostMessageW(self.hwnd, WM_ICON, self._names.index(name), 0)

    def close(self) -> None:
        user32.PostMessageW(self.hwnd, WM_CLOSE, 0, 0)
        self._thread.join(3)

    def _notify(self, what: int, icon: int = 0) -> None:
        n = NOTIFYICON(size=ctypes.sizeof(NOTIFYICON), hwnd=self.hwnd, id=1, flags=7, msg=WM_TRAY, icon=self._icons[icon], tip=self.tip)
        shell32.Shell_NotifyIconW(what, ctypes.byref(n))

    def _menu(self) -> None:
        menu = user32.CreatePopupMenu()
        user32.AppendMenuW(menu, 0, 1, "Show DeepDive")
        user32.AppendMenuW(menu, 0, 2, "Quit")
        p = w.POINT()
        user32.GetCursorPos(ctypes.byref(p))
        user32.SetForegroundWindow(self.hwnd)  # or the menu would not close when clicking elsewhere
        picked = user32.TrackPopupMenu(menu, 0x100 | 0x20, p.x, p.y, 0, self.hwnd, None)
        user32.DestroyMenu(menu)
        if picked:
            self.on("show" if picked == 1 else "quit")

    def _handle(self, hwnd, msg, wp, lp):
        if msg == WM_TRAY and lp == WM_LBUTTONUP:
            self.on("show")
        elif msg == WM_TRAY and lp == WM_RBUTTONUP:
            self._menu()
        elif msg == WM_ICON:
            self._notify(1, wp)
        elif msg == WM_HOTKEY:
            self.on("talk")
        elif msg == WM_CLOSE:
            self._notify(2)
            user32.UnregisterHotKey(hwnd, 1)
            user32.DestroyWindow(hwnd)
        elif msg == WM_DESTROY:
            user32.PostQuitMessage(0)
        else:
            return user32.DefWindowProcW(hwnd, msg, wp, lp)
        return 0

    def _run(self) -> None:
        self._proc = WNDPROC(self._handle)  # kept, or it would be freed while Windows still calls it
        inst = kernel32.GetModuleHandleW(None)
        name = f"DeepDiveTray{id(self)}"
        user32.RegisterClassW(ctypes.byref(WNDCLASS(proc=self._proc, inst=inst, name=name)))
        self.hwnd = user32.CreateWindowExW(0, name, "DeepDive tray", 0, 0, 0, 0, 0, None, None, inst, None)
        self._notify(0)
        self.shortcut_ok = bool(user32.RegisterHotKey(self.hwnd, 1, CTRL_SHIFT_ONCE, VK_SPACE))
        self._ready.set()
        msg = w.MSG()
        while user32.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
            user32.TranslateMessage(ctypes.byref(msg))
            user32.DispatchMessageW(ctypes.byref(msg))


def talk_key_down() -> bool:
    return bool(user32.GetAsyncKeyState(VK_SPACE) & 0x8000)
