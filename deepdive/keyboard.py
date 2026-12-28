"""Notices that a person pressed a key. It never looks at which key, and ignores keys sent by programs."""

from __future__ import annotations

import ctypes
import threading
from ctypes import wintypes as w

user32 = ctypes.WinDLL("user32", use_last_error=True)
HOOKPROC = ctypes.WINFUNCTYPE(ctypes.c_ssize_t, ctypes.c_int, w.WPARAM, w.LPARAM)
user32.SetWindowsHookExW.argtypes = [ctypes.c_int, HOOKPROC, w.HINSTANCE, w.DWORD]
user32.SetWindowsHookExW.restype = w.HHOOK
user32.CallNextHookEx.argtypes = [w.HHOOK, ctypes.c_int, w.WPARAM, w.LPARAM]
user32.CallNextHookEx.restype = ctypes.c_ssize_t
user32.UnhookWindowsHookEx.argtypes = [w.HHOOK]
WM_QUIT, WM_KEYDOWN, WM_SYSKEYDOWN, INJECTED = 0x12, 0x100, 0x104, 0x10


class RealKeys:
    """Calls `pressed` for each key a person presses, between creation and close()."""

    def __init__(self, pressed, programs_too: bool = False) -> None:
        self._pressed, self._all = pressed, programs_too
        self._ready = threading.Event()
        self._thread = threading.Thread(target=self._run, daemon=True)
        self._thread.start()
        self._ready.wait(2)

    def close(self) -> None:
        user32.PostThreadMessageW(self._id, WM_QUIT, 0, 0)
        self._thread.join(2)

    def _run(self) -> None:
        def seen(code, wp, lp):
            if code == 0 and wp in (WM_KEYDOWN, WM_SYSKEYDOWN):
                flags = ctypes.cast(lp, ctypes.POINTER(w.DWORD))[2]
                if self._all or not flags & INJECTED:
                    self._pressed()
            return user32.CallNextHookEx(None, code, wp, lp)

        proc = HOOKPROC(seen)
        self._id = ctypes.WinDLL("kernel32").GetCurrentThreadId()
        msg = w.MSG()
        user32.PeekMessageW(ctypes.byref(msg), None, 0, 0, 0)  # gives this thread a queue, so close() can reach it
        hook = user32.SetWindowsHookExW(13, proc, None, 0)
        self._ready.set()
        while user32.GetMessageW(ctypes.byref(msg), None, 0, 0) > 0:
            pass
        if hook:
            user32.UnhookWindowsHookEx(hook)
