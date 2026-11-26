"""Enable ANSI escape codes in Windows console."""

import ctypes
import sys


STD_OUTPUT_HANDLE = -11
ENABLE_VIRTUAL_TERMINAL_PROCESSING = 4


def enable_on_win32() -> None:
  """Enable ANSI escape codes in Windows console."""
  if sys.platform == "win32":
    kernel32 = ctypes.windll.kernel32
    handle = kernel32.GetStdHandle(STD_OUTPUT_HANDLE)
    console_mode = ctypes.c_uint32()
    if kernel32.GetConsoleMode(handle, ctypes.byref(console_mode)):
      kernel32.SetConsoleMode(handle, console_mode.value | ENABLE_VIRTUAL_TERMINAL_PROCESSING)
