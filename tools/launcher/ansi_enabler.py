"""Enable ANSI escape codes in Windows console."""

import ctypes
import sys


STD_OUTPUT_HANDLE = -11
ENABLE_VIRTUAL_TERMINAL_PROCESSING = 4


def enable_on_win32() -> None:
  """Enable ANSI escape codes in Windows console."""
  if sys.platform == "win32":
    kernel32 = ctypes.windll.kernel32
    get_std_handle = kernel32.GetStdHandle
    get_std_handle.argtypes = [ctypes.c_int32]
    get_std_handle.restype = ctypes.c_void_p

    get_console_mode = kernel32.GetConsoleMode
    get_console_mode.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_uint32)]
    get_console_mode.restype = ctypes.c_int32

    set_console_mode = kernel32.SetConsoleMode
    set_console_mode.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
    set_console_mode.restype = ctypes.c_int32

    handle = get_std_handle(STD_OUTPUT_HANDLE)
    console_mode = ctypes.c_uint32()
    if get_console_mode(handle, ctypes.byref(console_mode)):
      set_console_mode(handle, console_mode.value | ENABLE_VIRTUAL_TERMINAL_PROCESSING)
