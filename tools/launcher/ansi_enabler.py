"""Enable ANSI virtual-terminal escape processing on Windows TTY consoles respecting NO_COLOR."""

import ctypes
import os
import sys
from collections.abc import Mapping, Sequence
from typing import Protocol, TextIO, cast


STD_OUTPUT_HANDLE = -11
ENABLE_VIRTUAL_TERMINAL_PROCESSING = 4


class GetStdHandleFn(Protocol):
  argtypes: Sequence[object]
  restype: object

  def __call__(self, std_handle: int, /) -> int | None: ...


class GetConsoleModeFn(Protocol):
  argtypes: Sequence[object]
  restype: object

  def __call__(self, handle: int | None, mode_ref: object, /) -> int: ...


class SetConsoleModeFn(Protocol):
  argtypes: Sequence[object]
  restype: object

  def __call__(self, handle: int | None, mode: int, /) -> int: ...


class Kernel32(Protocol):
  GetStdHandle: GetStdHandleFn
  GetConsoleMode: GetConsoleModeFn
  SetConsoleMode: SetConsoleModeFn


class _WinDllLoader(Protocol):
  kernel32: Kernel32


def should_enable_color(
  *,
  stream: TextIO | None = None,
  env: Mapping[str, str] | None = None,
) -> bool:
  """Return True only when NO_COLOR is unset/empty and the target output stream is a TTY."""
  effective_env = os.environ if env is None else env
  if effective_env.get("NO_COLOR", "") != "":
    return False
  target_stream = sys.stdout if stream is None else stream
  return bool(target_stream.isatty())


def enable_on_win32(
  *,
  stream: TextIO | None = None,
  env: Mapping[str, str] | None = None,
  kernel32: Kernel32 | None = None,
) -> bool:
  """Enable Win32 console virtual-terminal output when running on an interactive Windows TTY without NO_COLOR."""
  if sys.platform != "win32" or not should_enable_color(stream=stream, env=env):
    return False

  resolved_kernel32 = kernel32
  if resolved_kernel32 is None:
    windll_obj: object = getattr(ctypes, "windll", None)
    if windll_obj is None:
      return False
    resolved_kernel32 = cast("_WinDllLoader", windll_obj).kernel32

  get_std_handle = resolved_kernel32.GetStdHandle
  get_std_handle.argtypes = [ctypes.c_int32]
  get_std_handle.restype = ctypes.c_void_p

  get_console_mode = resolved_kernel32.GetConsoleMode
  get_console_mode.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
  get_console_mode.restype = ctypes.c_int32

  set_console_mode = resolved_kernel32.SetConsoleMode
  set_console_mode.argtypes = [ctypes.c_void_p, ctypes.c_uint32]
  set_console_mode.restype = ctypes.c_int32

  handle = get_std_handle(STD_OUTPUT_HANDLE)
  console_mode = ctypes.c_uint32()
  if get_console_mode(handle, ctypes.byref(console_mode)):
    return bool(set_console_mode(handle, console_mode.value | ENABLE_VIRTUAL_TERMINAL_PROCESSING))
  return False
