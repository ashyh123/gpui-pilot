#!/usr/bin/env python3
"""Post a raw macOS left mouse click at logical screen coordinates (x, y).

Used only by scripts/demo-race.sh Act 1 to demonstrate why blind
read-then-click-coordinates automation misfires when UI shifts.

Requirements:
  - macOS only.
  - Grant your terminal Accessibility permission:
    System Settings › Privacy & Security › Accessibility
  - Target window must be visible on screen (do NOT launch with --background).
"""

import ctypes
import ctypes.util
import os
import sys
import time

K_CG_EVENT_LEFT_MOUSE_DOWN = 1
K_CG_EVENT_LEFT_MOUSE_UP = 2
K_CG_EVENT_MOUSE_MOVED = 5
K_CG_MOUSE_BUTTON_LEFT = 0
K_CG_HID_EVENT_TAP = 0


class CGPoint(ctypes.Structure):
    _fields_ = [("x", ctypes.c_double), ("y", ctypes.c_double)]


def load_frameworks():
    cg_path = ctypes.util.find_library("CoreGraphics")
    app_path = ctypes.util.find_library("ApplicationServices")
    if not cg_path or not app_path:
        raise RuntimeError("CoreGraphics/ApplicationServices frameworks unavailable (macOS only)")

    cg = ctypes.CDLL(cg_path)
    app = ctypes.CDLL(app_path)

    app.AXIsProcessTrusted.restype = ctypes.c_bool
    app.AXIsProcessTrusted.argtypes = []

    cg.CGEventCreateMouseEvent.restype = ctypes.c_void_p
    cg.CGEventCreateMouseEvent.argtypes = [
        ctypes.c_void_p,
        ctypes.c_uint32,
        CGPoint,
        ctypes.c_uint32,
    ]
    cg.CGEventPost.restype = None
    cg.CGEventPost.argtypes = [ctypes.c_uint32, ctypes.c_void_p]
    cg.CFRelease.restype = None
    cg.CFRelease.argtypes = [ctypes.c_void_p]
    return cg, app


def post_mouse_event(cg, event_type, point):
    event = cg.CGEventCreateMouseEvent(None, event_type, point, K_CG_MOUSE_BUTTON_LEFT)
    if not event:
        raise RuntimeError(f"CGEventCreateMouseEvent returned NULL for event {event_type}")
    try:
        cg.CGEventPost(K_CG_HID_EVENT_TAP, event)
    finally:
        cg.CFRelease(event)


def click_at(x: float, y: float) -> int:
    cg, app = load_frameworks()
    if not app.AXIsProcessTrusted():
        terminal = os.environ.get("TERM_PROGRAM", "").strip() or "your terminal"
        print(
            "error: Accessibility permission is required to post CGEvent mouse clicks.\n"
            f"Enable {terminal} in: System Settings › Privacy & Security › Accessibility\n"
            "and ensure the target window is visible (do not pass --background).",
            file=sys.stderr,
        )
        return 3

    point = CGPoint(x, y)
    post_mouse_event(cg, K_CG_EVENT_MOUSE_MOVED, point)
    time.sleep(0.03)
    post_mouse_event(cg, K_CG_EVENT_LEFT_MOUSE_DOWN, point)
    time.sleep(0.05)
    post_mouse_event(cg, K_CG_EVENT_LEFT_MOUSE_UP, point)
    return 0


def main(argv: list[str]) -> int:
    if sys.platform != "darwin":
        print("error: naive_click.py requires macOS CoreGraphics", file=sys.stderr)
        return 1
    if len(argv) != 3:
        print("Usage: python3 scripts/naive_click.py <screen_x> <screen_y>", file=sys.stderr)
        return 2
    try:
        x = float(argv[1])
        y = float(argv[2])
    except ValueError:
        print("error: screen_x and screen_y must be numbers", file=sys.stderr)
        return 2
    return click_at(x, y)


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
