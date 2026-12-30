#!/usr/bin/env python3
"""A virtual pointer that stays, for driving a Wayland client in a private headless compositor (scripts/test-switcher.sh).

`wlrctl pointer …` adds a pointer for one move and takes it away again: in a compositor with no input devices of its own
the seat then has no pointer most of the time, and a client binds its wl_pointer too late to see the move. This one
speaks zwlr_virtual_pointer_v1 on the wire (no Wayland library needed) and keeps its pointer until stdin closes.

Usage: wl-pointer.py <width> <height> [<seat>]   (the output's size: moves are in its pixels; the seat by its name,
else the compositor's default one)
Reads lines on stdin: `move X Y`, `click` (the left button; `press` / `release`: its halves), `wheel N` (N notches,
+ = down); answers `ok` to each once the compositor has handled it (a roundtrip), `ready` once the pointer is there.
"""
import os
import socket
import struct
import sys
import time

BTN_LEFT = 0x110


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

    def send(self, obj, opcode, *args):
        body = b""
        for a in args:
            if isinstance(a, str):
                s = a.encode() + b"\0"
                body += struct.pack("<I", len(s)) + s + b"\0" * (-len(s) % 4)
            else:
                body += struct.pack("<i" if a < 0 else "<I", a)
        self.sock.sendall(struct.pack("<II", obj, (8 + len(body)) << 16 | opcode) + body)

    def roundtrip(self, on_event=None):
        """wl_display.sync, handing every event before its done to `on_event`."""
        cb = self.new_id()
        self.send(1, 0, cb)
        while True:
            data = self.sock.recv(65536)
            if not data:
                sys.exit("wl-pointer: the compositor closed the connection")
            self.buf += data
            while len(self.buf) >= 8:
                obj, size_op = struct.unpack_from("<II", self.buf)
                size = size_op >> 16
                if len(self.buf) < size:
                    break
                op, body, self.buf = size_op & 0xFFFF, self.buf[8:size], self.buf[size:]
                if obj == 1 and op == 0:
                    sys.exit(f"wl-pointer: protocol error {body!r}")
                if obj == cb and op == 0:
                    return
                if on_event:
                    on_event(obj, op, body)


def ms():
    return int(time.monotonic() * 1000) & 0xFFFFFFFF


def main():
    w, h = int(sys.argv[1]), int(sys.argv[2])
    wl = Wayland()
    registry = wl.new_id()
    wl.send(1, 1, registry)
    found = {}
    seats = []

    def on_global(obj, op, body):
        if obj == registry and op == 0:
            name, n = struct.unpack_from("<II", body)
            interface = body[8:8 + n - 1].decode()
            found[interface] = name
            if interface == "wl_seat":
                seats.append(name)

    wl.roundtrip(on_global)
    name = found.get("zwlr_virtual_pointer_manager_v1")
    if name is None:
        sys.exit("wl-pointer: the compositor has no zwlr_virtual_pointer_manager_v1")
    manager = wl.new_id()
    wl.send(registry, 0, name, "zwlr_virtual_pointer_manager_v1", 1, manager)
    seat = 0  # the default seat
    if len(sys.argv) > 3:
        ids, names = [], {}
        for g in seats:
            ids.append(wl.new_id())
            wl.send(registry, 0, g, "wl_seat", 2, ids[-1])

        def on_seat(obj, op, body):
            if obj in ids and op == 1:  # wl_seat.name
                (n,) = struct.unpack_from("<I", body)
                names[body[4:4 + n - 1].decode()] = obj

        wl.roundtrip(on_seat)
        seat = names.get(sys.argv[3]) or sys.exit(f"wl-pointer: no seat {sys.argv[3]} (seats: {', '.join(names)})")
    pointer = wl.new_id()
    wl.send(manager, 0, seat, pointer)
    wl.roundtrip()
    print("ready", flush=True)
    for line in sys.stdin:
        cmd = line.split()
        if not cmd:
            continue
        if cmd[0] == "move":
            wl.send(pointer, 1, ms(), int(cmd[1]), int(cmd[2]), w, h)  # motion_absolute
            wl.send(pointer, 4)  # frame
        elif cmd[0] in ("click", "press", "release"):
            for state in {"click": (1, 0), "press": (1,), "release": (0,)}[cmd[0]]:
                wl.send(pointer, 2, ms(), BTN_LEFT, state)  # button
                wl.send(pointer, 4)
        elif cmd[0] == "wheel":
            n = int(cmd[1])
            wl.send(pointer, 5, 0)  # axis_source: wheel
            wl.send(pointer, 7, ms(), 0, n * 15 * 256, n)  # axis_discrete: vertical, 15 px a notch (wl_fixed)
            wl.send(pointer, 4)
        else:
            print(f"unknown: {line.strip()}", flush=True)
            continue
        wl.roundtrip()
        print("ok", flush=True)


if __name__ == "__main__":
    main()
