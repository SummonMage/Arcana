"""Inspect the actual player cursor inside compare-sprite.sh's private Xvfb."""
import ctypes as c
import json
import os
from pathlib import Path
import shutil
import subprocess as sp
import sys
import time


class Cursor(c.Structure):
    _fields_ = [
        ("x", c.c_short), ("y", c.c_short),
        ("width", c.c_ushort), ("height", c.c_ushort),
        ("hx", c.c_ushort), ("hy", c.c_ushort),
        ("serial", c.c_ulong), ("pixels", c.POINTER(c.c_ulong)),
    ]


def check(player, filename, clock):
    x11 = c.CDLL("libX11.so.6")
    x11.XOpenDisplay.restype = c.c_void_p
    connection = c.c_void_p(x11.XOpenDisplay(None))
    if not connection:
        raise RuntimeError("cannot connect to private Xvfb")
    fixes = c.CDLL("libXfixes.so.3")
    fixes.XFixesGetCursorImage.restype = c.POINTER(Cursor)
    rgba = sp.check_output(["magick", filename, "-depth", "8", "rgba:-"])
    assert len(rgba) == 1375 * 685 * 4

    def capture():
        ptr = fixes.XFixesGetCursorImage(connection)
        try:
            image = ptr.contents
            size = image.width * image.height
            return (image.width, image.height, image.hx, image.hy,
                    bytes((pixel >> 24) & 255 for pixel in image.pixels[:size]))
        finally:
            x11.XFree(ptr)

    def expect(frame, crop=0, flip_x=False, flip_y=False):
        size = 32 if crop else 64
        left = frame * 69 + (32 if crop in (2, 4) else 0)
        top = 32 if crop in (3, 4) else 0
        xs = range(left, left + size)
        ys = range(top, top + size)
        mask = bytes(rgba[(1375*y + x)*4 + 3]
                     for y in (ys[::-1] if flip_y else ys)
                     for x in (xs[::-1] if flip_x else xs))
        target = size, size, size//2 - flip_x, size//2 - flip_y, mask
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            if player.poll() is not None:
                raise RuntimeError(f"player exited {player.returncode}")
            actual = capture()
            if actual == target:
                return
            time.sleep(.05)
        raise AssertionError(f"{frame=} {crop=} {flip_x=} {flip_y=}: "
                             f"expected {target[:4]}, got {actual[:4]}, "
                             f"{sum(a != b for a, b in zip(mask, actual[4]))} mask differences")

    window = sp.check_output(["xdotool", "search", "--sync", "--onlyvisible",
                              "--pid", str(player.pid)], timeout=45).splitlines()[0]
    sp.run(["xdotool", "windowfocus", window, "mousemove", "--window", window,
            "180", "140"], check=True)
    expect(0)
    for frame in (1, 2):
        with clock.open("ab") as f:
            f.write(b"x")
        expect(frame)
    for key, crop, fx, fy in [
        ("x", 0, True, False), ("y", 0, True, True),
        *(("c", quadrant, True, True) for quadrant in (1, 2, 3, 4, 0)),
    ]:
        sp.run(["xdotool", "key", "--delay", "100", key], check=True)
        expect(2, crop, fx, fy)
    x11.XCloseDisplay(connection)
    print("PASS: native X11 cursor masks and hotspots: 3 cells, both flips, 4 crops and restore")


def main(tmp, assets, executable):
    assert os.environ["DISPLAY"] == ":" + (tmp / "display").read_text().strip()
    ops = json.loads((tmp / "ops.json").read_text())
    for op in ops:
        if op.pop("op") != "createEntity":
            raise ValueError("unexpected cursor operation")
    (tmp / "scenes").mkdir()
    (tmp / "scenes/main.scene.json").write_text(json.dumps({"name": "main", "entities": ops}))
    shutil.copyfile("examples/driving/project/arcana.toml", tmp / "arcana.toml")
    texture = ops[0]["components"][0]["data"]["texture"]
    filename = tmp / "assets" / texture
    filename.parent.mkdir(parents=True)
    shutil.copyfile(assets / texture, filename)
    clock = tmp / "clock"
    clock.touch()
    env = dict(os.environ, BEVY_ASSET_ROOT=str(tmp), ARCANA_SCREENSHOT_CLOCK=str(clock),
               RUST_LOG="error")
    env.pop("WAYLAND_SOCKET", None)
    with sp.Popen([executable, tmp, "--window"], env=env) as player:
        try:
            check(player, filename, clock)
        finally:
            player.kill()


if __name__ == "__main__":
    main(*(Path(arg).resolve() for arg in sys.argv[1:]))
