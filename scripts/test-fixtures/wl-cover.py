#!/usr/bin/env python3
"""A fullscreen window that covers an output, for a test in a private headless compositor (the player's desktop pointer
test in `src/player/tests/api.rs`): the pointer over it is over a window, never over the wallpaper.

It speaks xdg-shell on the wire (no Wayland library needed), draws one opaque grey buffer at the size the compositor
asks for and keeps the window until stdin closes.

Usage: wl-cover.py
Prints `ready` once its buffer is on screen, then `enter` each time the pointer comes onto it (wl_pointer.enter).
"""
import mmap
import os
import select
import socket
import struct
import sys

XRGB8888 = 1


class Wayland:
    def __init__(self):
        path = os.environ.get("WAYLAND_DISPLAY", "wayland-0")
        if not os.path.isabs(path):
            path = os.path.join(os.environ["XDG_RUNTIME_DIR"], path)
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
            socket.send_fds(self.sock, [msg], [fd])

    def pump(self, on_event, stop_on=None):
        """Handles every complete event in the buffer; with `stop_on` (an object id) returns when its event 0 arrives."""
        while len(self.buf) >= 8:
            obj, size_op = struct.unpack_from("<II", self.buf)
            size = size_op >> 16
            if len(self.buf) < size:
                break
            op, body, self.buf = size_op & 0xFFFF, self.buf[8:size], self.buf[size:]
            if obj == 1 and op == 0:
                sys.exit(f"wl-cover: protocol error {body!r}")
            if stop_on is not None and obj == stop_on and op == 0:
                return True
            on_event(obj, op, body)
        return False

    def read(self):
        data = self.sock.recv(65536)
        if not data:
            sys.exit("wl-cover: the compositor closed the connection")
        self.buf += data

    def roundtrip(self, on_event):
        cb = self.new_id()
        self.send(1, 0, cb)
        while not self.pump(on_event, cb):
            self.read()


def main():
    wl = Wayland()
    registry = wl.new_id()
    wl.send(1, 1, registry)
    found = {}

    def on_global(obj, op, body):
        if obj == registry and op == 0:
            name, n = struct.unpack_from("<II", body)
            found.setdefault(body[8:8 + n - 1].decode(), name)

    wl.roundtrip(on_global)

    def bind(interface, version):
        if interface not in found:
            sys.exit(f"wl-cover: the compositor has no {interface}")
        obj = wl.new_id()
        wl.send(registry, 0, found[interface], interface, version, obj)
        return obj

    compositor, shm, wm_base, seat = bind("wl_compositor", 4), bind("wl_shm", 1), bind("xdg_wm_base", 1), bind("wl_seat", 5)
    pointer = wl.new_id()
    wl.send(seat, 0, pointer)  # wl_seat.get_pointer
    surface = wl.new_id()
    wl.send(compositor, 0, surface)  # create_surface
    xdg_surface = wl.new_id()
    wl.send(wm_base, 2, xdg_surface, surface)  # get_xdg_surface
    toplevel = wl.new_id()
    wl.send(xdg_surface, 1, toplevel)  # get_toplevel
    wl.send(toplevel, 3, "liascape-test-cover")  # set_app_id
    wl.send(toplevel, 11, 0)  # set_fullscreen on the compositor's choice of output
    wl.send(surface, 6)  # commit: ask for the first configure
    size = [0, 0]
    serial = [None]
    drawn = [False]

    def on_event(obj, op, body):
        if obj == wm_base and op == 0:  # ping
            wl.send(wm_base, 3, struct.unpack_from("<I", body)[0])
        elif obj == toplevel and op == 0:  # configure(width, height, states)
            size[:] = struct.unpack_from("<ii", body)
        elif obj == xdg_surface and op == 0:  # configure(serial)
            serial[0] = struct.unpack_from("<I", body)[0]
        elif obj == pointer and op == 0:  # enter
            print("enter", flush=True)

    while serial[0] is None:
        wl.read()
        wl.pump(on_event)
    w, h = size[0] or 640, size[1] or 360
    wl.send(xdg_surface, 4, serial[0])  # ack_configure
    stride = w * 4
    fd = os.memfd_create("wl-cover")
    os.ftruncate(fd, stride * h)
    with mmap.mmap(fd, stride * h) as m:
        m.write(b"\x60\x60\x60\xff" * (w * h))
    pool = wl.new_id()
    wl.send(shm, 0, pool, stride * h, fd=fd)  # create_pool(id, fd, size): the fd goes beside the message
    os.close(fd)
    buffer = wl.new_id()
    wl.send(pool, 0, buffer, 0, w, h, stride, XRGB8888)  # create_buffer
    wl.send(surface, 1, buffer, 0, 0)  # attach
    wl.send(surface, 2, 0, 0, w, h)  # damage
    wl.send(surface, 6)  # commit
    wl.roundtrip(on_event)
    drawn[0] = True
    print("ready", flush=True)
    while True:
        r, _, _ = select.select([wl.sock, sys.stdin], [], [])
        if sys.stdin in r and not sys.stdin.readline():
            return
        if wl.sock in r:
            wl.read()
            wl.pump(on_event)


if __name__ == "__main__":
    main()
