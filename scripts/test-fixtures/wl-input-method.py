#!/usr/bin/env python3
"""A fake input method (zwp_input_method_v2) for driving a client's zwp_text_input_v3 in a private headless compositor
(scripts/test-switcher.sh). Sway relays a text input's enable / surrounding text / cursor rectangle to it and its
preedit / commit / delete back, which is what a real IME (fcitx5, ibus) does; this one speaks the protocol on the wire
(no Wayland library needed) and types what a line on stdin says. It grabs no keyboard: keys reach the client as they are.

Usage: wl-input-method.py          (the first seat with a keyboard)
Prints `ready` once it holds the seat's input method. Reads lines on stdin, each answered with one line:
  wait-active [SECONDS]      wait for a text input to be enabled on the seat       -> ok | timeout
  wait-inactive [SECONDS]    wait for it to be disabled again                      -> ok | timeout
  wait-text TEXT             wait (3 s) for the client's surrounding text to be TEXT -> ok | timeout
  preedit BEGIN END TEXT     show TEXT as the composition (cursor BEGIN..END in bytes, -1 hides it) -> ok
  commit TEXT                end the composition and insert TEXT                    -> ok
  delete BEFORE AFTER        delete that many bytes around the cursor              -> ok
  state                      -> ok {"active": bool, "text": str, "cursor": int, "rect": null}
"""
import json
import os
import socket
import struct
import sys
import time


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
                sys.exit("wl-input-method: the compositor closed the connection")
            self.buf += data
            while len(self.buf) >= 8:
                obj, size_op = struct.unpack_from("<II", self.buf)
                size = size_op >> 16
                if len(self.buf) < size:
                    break
                op, body, self.buf = size_op & 0xFFFF, self.buf[8:size], self.buf[size:]
                if obj == 1 and op == 0:
                    sys.exit(f"wl-input-method: protocol error {body!r}")
                if obj == cb and op == 0:
                    return
                if on_event:
                    on_event(obj, op, body)


def string_at(body, at):
    (n,) = struct.unpack_from("<I", body, at)
    return body[at + 4:at + 4 + n - 1].decode(), at + 4 + (n + 3) // 4 * 4


class State:
    """What the compositor has told the input method (the protocol's double buffer: it applies at `done`)."""

    def __init__(self):
        self.pending = {"active": False, "text": "", "cursor": 0}
        self.current = dict(self.pending)
        self.serial = 0  # the done events received: what `commit` must carry

    def on_event(self, obj, op, body):
        if obj != self.im:
            return
        if op == 0:  # activate
            self.pending["active"] = True
        elif op == 1:  # deactivate
            self.pending = {"active": False, "text": "", "cursor": 0}
        elif op == 2:  # surrounding_text
            text, at = string_at(body, 0)
            self.pending["text"] = text
            self.pending["cursor"] = struct.unpack_from("<I", body, at)[0]
        elif op == 5:  # done
            self.serial += 1
            self.current = dict(self.pending)
        elif op == 6:  # unavailable
            sys.exit("wl-input-method: another input method already holds the seat")


def main():
    wl = Wayland()
    registry = wl.new_id()
    wl.send(1, 1, registry)
    found, seats = {}, []

    def on_global(obj, op, body):
        if obj == registry and op == 0:
            name, n = struct.unpack_from("<II", body)
            interface = body[8:8 + n - 1].decode()
            found[interface] = name
            if interface == "wl_seat":
                seats.append(name)

    wl.roundtrip(on_global)
    name = found.get("zwp_input_method_manager_v2")
    if name is None or not seats:
        sys.exit("wl-input-method: the compositor has no zwp_input_method_manager_v2 or no seat")
    # The seat that has the keyboard: the compositor relays a text input only to the input method of the seat its
    # focused keyboard belongs to, and a headless Sway's virtual keyboard may sit on any of its seats.
    ids, caps = [], {}
    for g in seats:
        ids.append(wl.new_id())
        wl.send(registry, 0, g, "wl_seat", 1, ids[-1])

    def on_seat(obj, op, body):
        if obj in ids and op == 0:  # wl_seat.capabilities
            caps[obj] = struct.unpack_from("<I", body)[0]

    wl.roundtrip(on_seat)
    seat = next((i for i in ids if caps.get(i, 0) & 2), ids[0])  # 2 = keyboard
    manager, im = wl.new_id(), wl.new_id()
    wl.send(registry, 0, name, "zwp_input_method_manager_v2", 1, manager)
    wl.send(manager, 0, seat, im)  # get_input_method
    st = State()
    st.im = im
    wl.roundtrip(st.on_event)
    print("ready", flush=True)

    def pump():
        wl.roundtrip(st.on_event)

    def commit():
        # The compositor drops a commit whose serial isn't the number of `done`s it has sent: the client's own updates
        # (the caret moving under a preedit) send more, so take in what is waiting first.
        pump()
        wl.send(im, 3, st.serial)  # commit
        pump()

    def wait(cond, secs):
        end = time.monotonic() + secs
        while time.monotonic() < end:
            pump()
            if cond():
                return True
            time.sleep(0.03)
        return False

    for line in sys.stdin:
        cmd, _, rest = line.rstrip("\n").partition(" ")
        if cmd == "wait-active":
            print("ok" if wait(lambda: st.current["active"], float(rest or 5)) else "timeout", flush=True)
        elif cmd == "wait-inactive":
            print("ok" if wait(lambda: not st.current["active"], float(rest or 5)) else "timeout", flush=True)
        elif cmd == "wait-text":
            print("ok" if wait(lambda: st.current["text"] == rest, 3) else "timeout", flush=True)
        elif cmd == "preedit":
            begin, end, text = rest.split(" ", 2)
            wl.send(im, 1, text, int(begin), int(end))  # set_preedit_string
            commit()
            print("ok", flush=True)
        elif cmd == "commit":
            wl.send(im, 0, rest)  # commit_string
            wl.send(im, 1, "", 0, 0)  # the composition ends with it
            commit()
            print("ok", flush=True)
        elif cmd == "delete":
            before, after = rest.split()
            wl.send(im, 2, int(before), int(after))  # delete_surrounding_text
            commit()
            print("ok", flush=True)
        elif cmd == "state":
            pump()
            print("ok " + json.dumps(st.current, ensure_ascii=False), flush=True)
        else:
            print(f"unknown: {line.strip()}", flush=True)


if __name__ == "__main__":
    sys.stdin.reconfigure(encoding="utf-8")
    sys.stdout.reconfigure(encoding="utf-8")
    main()
