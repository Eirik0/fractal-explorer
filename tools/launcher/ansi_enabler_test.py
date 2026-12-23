"""Unit tests for tools.launcher.ansi_enabler."""

import ctypes
import io
from collections.abc import Sequence
from typing import TextIO, cast

import pytest

from tools.launcher import ansi_enabler, dev


class _FakeTty(io.StringIO):
  def isatty(self) -> bool:
    return True


class _FakeGetStdHandle:
  argtypes: Sequence[object]
  restype: object
  calls: list[int]

  def __init__(self) -> None:
    self.argtypes = ()
    self.restype = None
    self.calls = []

  def __call__(self, std_handle: int, /) -> int | None:
    self.calls.append(std_handle)
    return 99


class _FakeGetConsoleMode:
  argtypes: Sequence[object]
  restype: object
  initial_mode: int

  def __init__(self, initial_mode: int = 1) -> None:
    self.argtypes = ()
    self.restype = None
    self.initial_mode = initial_mode

  def __call__(self, _handle: int | None, mode_ref: object, /) -> int:
    # Write directly to the c_uint32 passed via ctypes.byref without ctypes.POINTER.
    mode_object = getattr(mode_ref, "_obj", None)
    if isinstance(mode_object, ctypes.c_uint32):
      mode_object.value = self.initial_mode
    return 1


class _FakeSetConsoleMode:
  argtypes: Sequence[object]
  restype: object
  calls: list[tuple[int | None, int]]

  def __init__(self) -> None:
    self.argtypes = ()
    self.restype = None
    self.calls = []

  def __call__(self, handle: int | None, mode: int, /) -> int:
    self.calls.append((handle, mode))
    return 1


class _FakeKernel32:
  GetStdHandle: ansi_enabler.GetStdHandleFn
  GetConsoleMode: ansi_enabler.GetConsoleModeFn
  SetConsoleMode: ansi_enabler.SetConsoleModeFn
  std_handle_fn: _FakeGetStdHandle
  set_mode_fn: _FakeSetConsoleMode

  def __init__(self) -> None:
    self.std_handle_fn = _FakeGetStdHandle()
    self.set_mode_fn = _FakeSetConsoleMode()
    self.GetStdHandle = self.std_handle_fn
    self.GetConsoleMode = _FakeGetConsoleMode(initial_mode=1)
    self.SetConsoleMode = self.set_mode_fn


def test_ansi_enabler_respects_platform_no_color_tty_and_sets_vt_flag(
  monkeypatch: pytest.MonkeyPatch,
) -> None:
  tty = cast("TextIO", _FakeTty())
  pipe = cast("TextIO", io.StringIO())
  fake_k32 = _FakeKernel32()

  monkeypatch.setattr(ansi_enabler.sys, "platform", "linux")
  assert ansi_enabler.enable_on_win32(stream=tty, env={}, kernel32=fake_k32) is False
  assert fake_k32.set_mode_fn.calls == []

  monkeypatch.setattr(ansi_enabler.sys, "platform", "win32")
  assert ansi_enabler.enable_on_win32(stream=pipe, env={}, kernel32=fake_k32) is False
  assert ansi_enabler.enable_on_win32(stream=tty, env={"NO_COLOR": "1"}, kernel32=fake_k32) is False
  assert fake_k32.set_mode_fn.calls == []

  assert ansi_enabler.enable_on_win32(stream=tty, env={"NO_COLOR": ""}, kernel32=fake_k32) is True
  assert fake_k32.std_handle_fn.calls == [ansi_enabler.STD_OUTPUT_HANDLE]
  assert fake_k32.set_mode_fn.calls == [(99, 1 | ansi_enabler.ENABLE_VIRTUAL_TERMINAL_PROCESSING)]

  assert dev.run_cli(["--unexpected"]) == 2
