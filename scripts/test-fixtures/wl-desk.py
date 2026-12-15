#!/usr/bin/env python3
"""A desktop picture for a private headless compositor that draws none of its own (KWin without Plasma's shell):
a background layer-shell surface showing a PPM, for scripts/test-switcher.sh § kwin (a blur needs edges behind it).
And a keyboard there: KWin has no zwp_virtual_keyboard_v1 for wtype, but its own org_kde_kwin_fake_input.

Speaks the Wayland wire protocol itself (no Wayland library needed), like wl-pointer.py beside it.

Usage: wl-desk.py <picture.ppm>   (binary P6, the output's size). Prints `ready` once the compositor has the picture,
then keeps it (and the keyboard, so a client can bind it) up until stdin closes. Reads lines on stdin: `key <evdev
code>` (pressed and let go), answered `ok` once the compositor has handled it, or why not.
"""
import mmap
import os
import socket
import struct
import sys

XRGB8888 = 1
ANCHOR_ALL = 1 | 2 | 4 | 8
FAKE_INPUT = "org_kde_kwin_fake_input"


class Wayland:
    def __init__(self):
        path = os.path.join(os.environ["XDG_RUNTIME_DIR"], os.environ.get("WAYLAND_DISPLAY", "wayland-0"))
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(path)
        self.next_id = 2
        self.buf = b""

    def new_id(self):
        self.next_id += 1
        return self.next_id - 1

    def send(self, obj, opcode, *args, fd=None):
        body = b""
        for a in args:
            if isinstance(a, str):
                s = a.encode() + b"\0"
                body += struct.pack("<I", len(s)) + s + b"\0" * (-len(s) % 4)
            else:
                body += struct.pack("<i" if a < 0 else "<I", a)
        msg = struct.pack("<II", obj, (8 + len(body)) << 16 | opcode) + body
        if fd is None:
            self.sock.sendall(msg)
        else:
            self.sock.sendmsg([msg], [(socket.SOL_SOCKET, socket.SCM_RIGHTS, struct.pack("i", fd))])

    def roundtrip(self, on_event=None):
        """wl_display.sync, handing every event before its done to `on_event`."""
        cb = self.new_id()
        self.send(1, 0, cb)
        while True:
            data = self.sock.recv(65536)
            if not data:
                sys.exit("wl-desk: the compositor closed the connection")
            self.buf += data
            while len(self.buf) >= 8:
                obj, size_op = struct.unpack_from("<II", self.buf)
                size = size_op >> 16
                if len(self.buf) < size:
                    break
                op, body, self.buf = size_op & 0xFFFF, self.buf[8:size], self.buf[size:]
                if obj == 1 and op == 0:
                    sys.exit(f"wl-desk: protocol error {body!r}")
                if obj == cb and op == 0:
                    return
                if on_event:
                    on_event(obj, op, body)


def load_ppm(name):
    d = open(name, "rb").read()
    parts, i = [], 0
    while len(parts) < 4:
        while d[i:i + 1].isspace():
            i += 1
        j = i
        while not d[j:j + 1].isspace():
            j += 1
        parts.append(d[i:j])
        i = j
    if parts[0] != b"P6":
        sys.exit("wl-desk: not a binary PPM")
    return int(parts[1]), int(parts[2]), d[i + 1:]


def main():
    w, h, rgb = load_ppm(sys.argv[1])
    wl = Wayland()
    registry = wl.new_id()
    wl.send(1, 1, registry)
    found = {}

    def on_global(obj, op, body):
        if obj == registry and op == 0:
            name, n = struct.unpack_from("<II", body)
            found[body[8:8 + n - 1].decode()] = name

    wl.roundtrip(on_global)
    for need in ("wl_compositor", "wl_shm", "zwlr_layer_shell_v1"):
        if need not in found:
            sys.exit(f"wl-desk: the compositor has no {need}")
    compositor, shm, shell = wl.new_id(), wl.new_id(), wl.new_id()
    wl.send(registry, 0, found["wl_compositor"], "wl_compositor", 4, compositor)
    wl.send(registry, 0, found["wl_shm"], "wl_shm", 1, shm)
    wl.send(registry, 0, found["zwlr_layer_shell_v1"], "zwlr_layer_shell_v1", 1, shell)

    stride = w * 4
    fd = os.memfd_create("wl-desk")
    os.ftruncate(fd, stride * h)
    px = mmap.mmap(fd, stride * h)
    xrgb = bytearray(stride * h)
    xrgb[0::4], xrgb[1::4], xrgb[2::4] = rgb[2::3], rgb[1::3], rgb[0::3]  # B, G, R, X in memory
    px[:] = bytes(xrgb)
    pool, buffer = wl.new_id(), wl.new_id()
    wl.send(shm, 0, pool, stride * h, fd=fd)  # create_pool(id, fd, size): the fd rides beside the body
    wl.send(pool, 0, buffer, 0, w, h, stride, XRGB8888)

    surface, layer = wl.new_id(), wl.new_id()
    wl.send(compositor, 0, surface)
    wl.send(shell, 0, layer, surface, 0, 0, "wl-desk")  # get_layer_surface(…, output: any, layer: background)
    wl.send(layer, 1, ANCHOR_ALL)  # set_anchor
    wl.send(layer, 2, -1)  # set_exclusive_zone
    wl.send(surface, 6)  # commit: ask for the configure
    serial = []

    def on_configure(obj, op, body):
        if obj == layer and op == 0:
            serial.append(struct.unpack_from("<I", body)[0])
        elif obj == layer and op == 1:
            sys.exit("wl-desk: the layer surface was closed")

    while not serial:
        wl.roundtrip(on_configure)
    wl.send(layer, 6, serial[0])  # ack_configure
    wl.send(surface, 1, buffer, 0, 0)  # attach
    wl.send(surface, 2, 0, 0, w, h)  # damage
    wl.send(surface, 6)  # commit
    keyboard = None
    if FAKE_INPUT in found:
        keyboard = wl.new_id()
        wl.send(registry, 0, found[FAKE_INPUT], FAKE_INPUT, 4, keyboard)  # 4: the first with keyboard_key
        wl.send(keyboard, 0, "wl-desk", "scripts/test-switcher.sh")  # authenticate
    wl.roundtrip()
    print("ready", flush=True)
    for line in sys.stdin:
        cmd = line.split()
        if len(cmd) != 2 or cmd[0] != "key":
            print(f"unknown: {line.strip()}", flush=True)
        elif keyboard is None:
            print(f"the compositor has no {FAKE_INPUT}", flush=True)
        else:
            for state in (1, 0):
                wl.send(keyboard, 10, int(cmd[1]), state)  # keyboard_key
            wl.roundtrip()
            print("ok", flush=True)


if __name__ == "__main__":
    main()
