#!/usr/bin/env python3
"""A Wayland socket in front of a compositor that watches (and can change) one client's wp_presentation feedback.

Every byte and file descriptor passes through; the messages are parsed only to find the client's feedback requests, the
commits that carry them and the compositor's answers. Each answer is one JSON line in --log: {"t": when it passed here,
"surface": 0 for the first surface asked about, 1 for the next, …, "ms": commit to shown, "discarded": bool}, timed by
this process on CLOCK_MONOTONIC as the commit passes: a second reading of what the player's `frames` probe calls
`screen`, made without the player. Only the first wp_presentation a connection binds is watched and changed: that is the
player's; a GL driver on the same connection may bind its own.

--mode  pass            change nothing
        hide            the compositor has no wp_presentation
        late=<ms>       every frame is said to be shown that much later (logged with it)
        discard=<n>     every n-th answer says the frame was never shown
        realtime        the presentation clock is CLOCK_REALTIME (its times moved onto it)
        badclock        the presentation clock is one nobody can read
        mute            no answer ever comes

Usage: wl-feedback-proxy.py --listen <socket> --upstream <socket> --log <file> [--mode <mode>]
Used by scripts/test-present-latency.sh. --selftest checks the message parsing alone (no compositor).
"""
import argparse
import json
import os
import socket
import struct
import sys
import threading
import time

U = struct.Struct("=I")
HEAD = struct.Struct("=II")
MAX_FDS = 28  # libwayland takes at most this many with one message
DISPLAY = 1
BAD_CLOCK = 4242


def mono():
    return time.clock_gettime_ns(time.CLOCK_MONOTONIC)


def message(obj, opcode, body=b""):
    return HEAD.pack(obj, (8 + len(body)) << 16 | opcode) + body


def split(buf):
    """The whole messages at the head of `buf` as (object, opcode, body), and what is left of it."""
    out, at = [], 0
    while len(buf) - at >= 8:
        obj, word = HEAD.unpack_from(buf, at)
        size = word >> 16
        if size < 8:
            raise ValueError(f"a message of {size} bytes")
        if len(buf) - at < size:
            break
        out.append((obj, word & 0xFFFF, bytes(buf[at + 8 : at + size])))
        at += size
    return out, buf[at:]


def string(body, at):
    n = U.unpack_from(body, at)[0]
    return body[at + 4 : at + 4 + max(n - 1, 0)].decode(), at + 4 + (n + 3) // 4 * 4


class Watch:
    """One connection's wp_presentation objects."""

    def __init__(self, mode, log):
        self.mode, _, arg = mode.partition("=")
        self.arg = float(arg) if arg else 0
        self.log = log
        self.lock = threading.Lock()
        self.registries = set()
        self.presentation, self.bound = None, False  # the first one bound
        self.surfaces, self.seen = {}, 0  # surface -> its running number: the client reuses object numbers
        self.asked = {}  # surface -> feedback objects waiting for its next commit
        self.sent = {}  # feedback object -> (surface's running number, commit time)
        self.answers = 0

    def forget(self, obj):
        self.registries.discard(obj)
        if obj == self.presentation:
            self.presentation = None
        self.surfaces.pop(obj, None)
        self.asked.pop(obj, None)
        self.sent.pop(obj, None)

    def request(self, obj, opcode, body):
        """A message of the client's; returned as it goes on."""
        with self.lock:
            if obj == DISPLAY and opcode == 1:  # get_registry
                self.registries.add(U.unpack(body)[0])
            elif obj in self.registries and opcode == 0:  # bind
                interface, at = string(body, 4)
                if interface == "wp_presentation" and not self.bound:
                    self.presentation, self.bound = U.unpack_from(body, at + 4)[0], True
            elif obj == self.presentation and opcode == 1:  # feedback
                surface, feedback = struct.unpack("=II", body)
                if surface not in self.surfaces:
                    self.surfaces[surface] = self.seen
                    self.seen += 1
                self.asked.setdefault(surface, []).append(feedback)
            elif opcode == 6 and obj in self.asked:  # wl_surface.commit
                now = mono()
                for feedback in self.asked.pop(obj):
                    self.sent[feedback] = (self.surfaces[obj], now)
        return message(obj, opcode, body)

    def event(self, obj, opcode, body):
        """A message of the compositor's; returned as it goes on (b"" = kept back)."""
        with self.lock:
            if obj == DISPLAY and opcode == 1:  # delete_id: the client may use the number again
                self.forget(U.unpack(body)[0])
            elif obj in self.registries and opcode == 0:  # global
                if self.mode == "hide" and string(body, 4)[0] == "wp_presentation":
                    return b""
            elif obj == self.presentation and opcode == 0:  # clock_id
                clock = {"realtime": time.CLOCK_REALTIME, "badclock": BAD_CLOCK}.get(self.mode)
                if clock is not None:
                    body = U.pack(clock)
            elif obj in self.sent and opcode in (1, 2):  # presented, discarded
                return self.answer(obj, opcode, body)
        return message(obj, opcode, body)

    def answer(self, obj, opcode, body):
        if self.mode == "mute":
            return b""
        surface, committed = self.sent.pop(obj)
        self.answers += 1
        if opcode == 1 and self.mode == "discard" and self.answers % int(self.arg) == 0:
            opcode, body = 2, b""
        ms = None
        if opcode == 1:
            hi, lo, ns, *rest = struct.unpack("=7I", body)
            at = (hi << 32 | lo) * 10**9 + ns
            if self.mode == "late":
                at += int(self.arg * 1e6)
            ms = (at - committed) / 1e6
            if self.mode == "realtime":
                at += time.clock_gettime_ns(time.CLOCK_REALTIME) - mono()
            sec, ns = divmod(at, 10**9)
            body = struct.pack("=7I", sec >> 32, sec & 0xFFFFFFFF, ns, *rest)
        self.log({"t": mono() / 1e6, "surface": surface, "ms": ms, "discarded": opcode == 2})
        return message(obj, opcode, body)


def pump(src, dst, change):
    """Pass everything `src` says on to `dst`, whole messages through `change`, each fd no later than its message."""
    buf, fds = b"", []
    try:
        while True:
            data, got, _, _ = socket.recv_fds(src, 65536, MAX_FDS)
            fds += got
            if not data:
                break
            whole, buf = split(buf + data)
            out = b"".join(change(*m) for m in whole)
            if not out:
                continue
            if len(fds) > MAX_FDS:
                raise ValueError(f"{len(fds)} fds held for one message")
            n = socket.send_fds(dst, [out], fds) if fds else 0
            dst.sendall(out[n:])
            for fd in fds:
                os.close(fd)
            fds = []
    except (ConnectionError, BrokenPipeError):
        pass
    except OSError as e:
        print(f"proxy: {e}", file=sys.stderr)
    finally:
        for fd in fds:
            os.close(fd)
        for s in (src, dst):
            try:
                s.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass


def serve(args):
    out, guard = open(args.log, "a", buffering=1), threading.Lock()

    def log(line):
        with guard:
            out.write(json.dumps(line) + "\n")

    listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    listener.bind(args.listen)
    listener.listen(8)
    while True:
        client, _ = listener.accept()
        server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        server.connect(args.upstream)
        watch = Watch(args.mode, log)
        for a, b, change in ((client, server, watch.request), (server, client, watch.event)):
            threading.Thread(target=pump, args=(a, b, change), daemon=True).start()


def selftest():
    def text(s):
        raw = s.encode() + b"\0"
        return U.pack(len(raw)) + raw + b"\0" * (-len(raw) % 4)

    def shown(at_ns, feedback=9):
        sec, ns = divmod(at_ns, 10**9)
        return feedback, 1, struct.pack("=7I", sec >> 32, sec & 0xFFFFFFFF, ns, 0, 0, 0, 0)

    def run(mode):
        lines = []
        w = Watch(mode, lines.append)
        w.request(DISPLAY, 1, U.pack(2))
        seen = w.event(2, 0, U.pack(5) + text("wp_presentation") + U.pack(2))
        w.request(2, 0, U.pack(5) + text("wp_presentation") + U.pack(1) + U.pack(3))
        clock = w.event(3, 0, U.pack(1))
        w.request(3, 1, struct.pack("=II", 7, 9))
        w.request(7, 6, b"")
        reply = w.event(*shown(mono() + 5_000_000))
        return seen, clock, reply, lines

    seen, clock, reply, lines = run("pass")
    assert split(seen + clock + reply[:-1])[1] == reply[:-1], "a cut message waits for its rest"
    assert len(split(seen + clock + reply)[0]) == 3
    assert len(lines) == 1 and lines[0]["surface"] == 0 and 5 <= lines[0]["ms"] < 25, lines
    assert run("hide")[0] == b""
    assert 45 <= run("late=40")[3][0]["ms"] < 65
    reply, lines = run("discard=1")[2:]
    assert reply == message(9, 2) and lines[0]["discarded"], (reply, lines)
    assert run("badclock")[1] == message(3, 0, U.pack(BAD_CLOCK))
    _, clock, reply, lines = run("realtime")
    hi, lo, *_ = struct.unpack("=7I", split(reply)[0][0][2])
    assert clock == message(3, 0, U.pack(0)) and abs((hi << 32 | lo) - time.time()) < 2 and lines[0]["ms"] < 25
    assert run("mute")[2:] == (b"", [])
    # an output off and on: the new surface gets the old one's object number and is another surface all the same; a
    # second wp_presentation (a GL driver's) is neither watched nor changed
    lines = []
    w = Watch("badclock", lines.append)

    def frame(surface, feedback, presentation=3):
        w.request(presentation, 1, struct.pack("=II", surface, feedback))
        w.request(surface, 6, b"")
        w.event(*shown(mono(), feedback))
        w.event(DISPLAY, 1, U.pack(feedback))

    w.request(DISPLAY, 1, U.pack(2))
    for new in (3, 4):
        w.request(2, 0, U.pack(5) + text("wp_presentation") + U.pack(1) + U.pack(new))
    assert w.event(4, 0, U.pack(1)) == message(4, 0, U.pack(1)) != w.event(3, 0, U.pack(1))
    frame(7, 9)
    frame(8, 9)
    frame(7, 9)
    frame(8, 9, presentation=4)
    w.event(DISPLAY, 1, U.pack(8))
    frame(8, 9)
    frame(7, 9)
    assert [line["surface"] for line in lines] == [0, 1, 0, 2, 0], lines
    a, b = socket.socketpair()
    c, d = socket.socketpair()
    threading.Thread(target=pump, args=(b, c, lambda *m: message(*m)), daemon=True).start()
    r, w = os.pipe()
    whole = message(4, 1, b"abcd")
    socket.send_fds(a, [whole[:5]], [w])
    a.sendall(whole[5:] + message(5, 0))
    got, fds = b"", []
    while len(got) < len(whole) + 8:
        data, new, _, _ = socket.recv_fds(d, 64, MAX_FDS)
        got, fds = got + data, fds + new
    os.write(fds[0], b"x")
    assert got == whole + message(5, 0) and len(fds) == 1 and os.read(r, 1) == b"x"
    print("selftest ok")


if __name__ == "__main__":
    p = argparse.ArgumentParser()
    p.add_argument("--listen")
    p.add_argument("--upstream")
    p.add_argument("--log")
    p.add_argument("--mode", default="pass")
    p.add_argument("--selftest", action="store_true")
    a = p.parse_args()
    if a.selftest:
        selftest()
    else:
        serve(a)
