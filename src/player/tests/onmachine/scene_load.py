#!/usr/bin/env python3
"""Scene load time, apply to first frame, split into phases, on a PRIVATE headless player.

    bash scripts/test-lock.sh python3 src/player/tests/onmachine/scene_load.py \
        --scene ~/.local/share/Steam/steamapps/workshop/content/431960/3042492564 [--scene …] \
        [--rounds 3] [--warm 3] [--bin src/player/target/release] [--out DIR]

Per round and scene, against one `serve --headless` started with fresh private cache dirs:
  cold    the first apply ever: the NVIDIA shader disk cache and the toGlsl cache emptied (before each scene's),
          the scene's files, WE's assets, the worker and its LWE core dropped from the page cache (posix_fadvise
          DONTNEED: clean pages only, no root; pages another process maps stay, as after a boot);
  warm    the same scene applied again (--warm times), a new worker each time, every cache full;
  boot    the files dropped again with the shader caches kept: the first apply after a reboot.
Each apply creates the source and shows it on the output (a cut) at t0, then times on the client's clock the
events the player streams: `worker.spawned`, `worker.ready` (the worker's Hello: exec, link, EGL), and
`source.ready` (the first latched frame). The worker's log tail adds its own split: the EGL setup (`gfx: … in`),
`lwe: loaded … in` (context + project; with `preloaded, waited`, it ran beside the EGL setup and `load` is only
the wait for it) and `built in`, and the core's phase timers (`WPENGINE_TIMING`, fork patch 0168: its `load` and
`first_frame` JSON lines; `b_gl_first` / `b_gl_repeat` split the driver's compiles and links into the pairs the build
links first and the ones it links again, of `b_programs` from `b_pairs` distinct pairs). A load the hang detector
killed counts its `restarts` instead of a split. One JSON line per apply goes to <out>/records.jsonl, a summary
(medians per scene and mode) to stdout.

--spare turns `player.scene_spare` on: each apply waits (≤ 20 s) for the spare worker first, so the scene takes a
worker whose EGL setup is done (`worker.adopted`, recorded as `spare`; no `spawn` / `exec_egl` phases then). The
spare only exists once a scene played, so each scene starts with a `prime` apply (not in the summary); the spare is
started anew after the caches are emptied for the `cold` one, and its memory is recorded then (`spare_idle`: RSS, PSS,
private dirty from smaps_rollup; VRAM from nvidia-smi's process table). Both modes wait --gap seconds between applies
(a spare's refill waits 2 s after a take), so neither meets a GPU or CPU the other didn't.

--first replaces cold / warm / boot with the first scene of a fresh player whose rotation holds that scene (a
`prog:main` with the scene as its item, never played; the scene applied as above). Per round and scene a prime
player applies it once (the shader caches filled, as for a scene played before), then two fresh players in the same
private dirs each create the rotation, wait --gap seconds (and, with --spare, for the spare) and apply it: `first`
with the files in the page cache (a player restart), `first_boot` with them dropped (a reboot). Without --spare it is
the first scene as it was before a rotation started the spare.

--keep-pages leaves the page cache alone (cold then empties only the shader caches, boot is a warm load): no disk
reads, for a run while someone uses the machine.

--cold-caches both,nv,lwe splits a first-ever load's shader work: each named cold variant empties only its caches
(`both`: NVIDIA's disk cache and the core's text cache, mode `cold`; `nv`: NVIDIA's only, `cold_nv`; `lwe`: the core's
only, `cold_lwe`). The first runs where `cold` does, the rest after the warm applies (the other cache full by then).

--prewarmed adds one `prewarmed` apply after them (a player asks for a scene once per run): both caches emptied as
for `cold`, the scene built by the player's prewarm (`scene.prewarm`, waited for; its `prewarm` record: the wait, the
process's run, its build; no build, no apply measured), the pages dropped as for `cold`, then the apply.

--capture also records the worker's VRAM then (`vram_mib`, nvidia-smi's process table): what the loaded scene holds.

Isolation: own XDG_RUNTIME_DIR / STATE / CACHE / CONFIG and socket under --out, no WAYLAND_DISPLAY / DISPLAY,
PipeWire and Pulse pointed at nothing, LIASCAPE_PLAYER_VRAM_PROBE=none (auto with --prewarmed: a prewarm needs a
VRAM reading). HOME stays real (WE's assets are found
through Steam). It kills only the serve it started.
"""

import argparse
import json
import os
import re
import shutil
import signal
import socket
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
COLD_MODES = {"both": "cold", "nv": "cold_nv", "lwe": "cold_lwe"}
CRATE = HERE.parent.parent


class Client:
    def __init__(self, path):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.connect(str(path))
        self.buf = b""
        self.n = 0

    def lines(self, timeout):
        """Yields (client time, parsed line) until `timeout` seconds pass with nothing."""
        self.sock.settimeout(timeout)
        while True:
            while b"\n" in self.buf:
                line, self.buf = self.buf.split(b"\n", 1)
                yield time.monotonic(), json.loads(line)
            try:
                chunk = self.sock.recv(1 << 20)
            except socket.timeout:
                return
            if not chunk:
                return
            self.buf += chunk

    def call(self, cmd, args=None, timeout=10.0):
        self.n += 1
        req = {"id": self.n, "cmd": cmd}
        if args is not None:
            req["args"] = args
        self.sock.sendall((json.dumps(req) + "\n").encode())
        for _, msg in self.lines(timeout):
            if msg.get("id") == self.n:
                if not msg.get("ok"):
                    raise RuntimeError(f"{cmd}: {msg.get('error')}")
                return msg.get("result")
        raise RuntimeError(f"{cmd}: no reply")


def evict(paths):
    """Drops each file's clean pages from the page cache; returns the bytes it asked about."""
    total = 0
    for root in paths:
        root = Path(root)
        files = [root] if root.is_file() else [p for p in root.rglob("*") if p.is_file()]
        for f in files:
            try:
                fd = os.open(f, os.O_RDONLY)
            except OSError:
                continue
            try:
                total += os.fstat(fd).st_size
                os.posix_fadvise(fd, 0, 0, os.POSIX_FADV_DONTNEED)
            finally:
                os.close(fd)
    return total


def core_of(worker):
    out = subprocess.run(["ldd", str(worker)], capture_output=True, text=True).stdout
    m = re.search(r"(\S*liblinux-wallpaperengine-core\.so\S*) => (\S+)", out)
    return Path(m.group(2)).resolve() if m else None


class Player:
    def __init__(self, bindir, priv, outputs, vram_probe="none"):
        self.bin = bindir / "liascape-player"
        self.priv = priv
        for d in ("state", "cache", "config"):
            (priv / d).mkdir(parents=True, exist_ok=True)
        # a unix socket path must stay under 108 bytes: the runtime dir is a short one of its own
        self.run = Path(tempfile.mkdtemp(prefix="lsl-"))
        self.sock = self.run / "lp.sock"
        env = dict(os.environ)
        for k in ("LD_LIBRARY_PATH", "WAYLAND_DISPLAY", "DISPLAY", "LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES"):
            env.pop(k, None)
        env.update(
            LIASCAPE_PLAYER_SOCKET=str(self.sock),
            XDG_RUNTIME_DIR=str(self.run),
            XDG_STATE_HOME=str(priv / "state"),
            XDG_CACHE_HOME=str(priv / "cache"),
            XDG_CONFIG_HOME=str(priv / "config"),
            __GL_SHADER_DISK_CACHE_PATH=str(priv / "cache" / "nv"),
            PIPEWIRE_RUNTIME_DIR=str(self.run),
            PIPEWIRE_REMOTE="liascape-scene-load-none",
            PULSE_SERVER=f"unix:{self.run / 'no-pulse'}",
            DBUS_SESSION_BUS_ADDRESS="unix:path=/nonexistent",
            LIASCAPE_PLAYER_VRAM_PROBE=vram_probe,
            LIASCAPE_SCENE_WORKER_BIN=str(bindir / "liascape-scene-worker"),
            WPENGINE_TIMING="1",
        )
        self.env = env
        check = subprocess.run([str(self.bin), "scene-check"], env=env, capture_output=True, text=True)
        self.check = json.loads(check.stdout)
        if not self.check.get("ok"):
            raise SystemExit(f"scene-check: {check.stdout}{check.stderr}")
        self.log = open(priv / "serve.log", "w")
        self.proc = subprocess.Popen(
            ["prlimit", "--core=1:1", str(self.bin), "serve", "--no-supervise", "--headless", "--outputs", outputs,
             "--clock", "real", "--ao", "null", "--log-level", "info"],
            env=env, stdout=self.log, stderr=subprocess.STDOUT, start_new_session=True,
        )
        for _ in range(150):
            try:
                self.ctl = Client(self.sock)
                self.ctl.call("hello", timeout=1.0)
                break
            except (OSError, RuntimeError):
                if self.proc.poll() is not None:
                    shutil.rmtree(self.run, ignore_errors=True)
                    raise SystemExit(f"serve exited: {(priv / 'serve.log').read_text()[-800:]}")
                time.sleep(0.1)
        else:
            raise SystemExit("serve never answered")
        self.sub = Client(self.sock)
        self.sub.call("subscribe", {"topics": ["source.", "worker."]})

    def spare(self, on):
        self.ctl.call("set", {"path": "player.scene_spare", "value": on})

    def respawn_spare(self):
        """Reaps the spare (off until the probe shows none) and turns it on again: a new one starts."""
        self.spare(False)
        end = time.monotonic() + 5.0
        while time.monotonic() < end and self.ctl.call("probe", {"name": "workers"}).get("spare", {}).get("state") != "none":
            time.sleep(0.05)
        self.spare(True)

    def wait_spare(self, timeout=20.0):
        """The spare worker's pid once it said Hello, else None after `timeout`."""
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            sp = self.ctl.call("probe", {"name": "workers"}).get("spare", {})
            if sp.get("hello") and sp.get("pid"):
                return sp["pid"]
            time.sleep(0.05)
        return None

    def apply(self, path, timeout, capture=None):
        """Shows `path` (a scene) on the output; returns the record of its load. `capture`: a PNG path for the
        source's picture 1 s after its first frame."""
        for _ in self.sub.lines(0.05):  # drop whatever came before
            pass
        t0 = time.monotonic()
        src = self.ctl.call("create", {"kind": "source", "props": {"kind": "scene", "path": str(path)}})["id"]
        self.ctl.call("set", {"path": "lay:*:main.content", "value": src})
        rec = {"scene": Path(path).name, "src": src}
        deadline = t0 + timeout
        while time.monotonic() < deadline and "ready_ms" not in rec:
            for t, ev in self.sub.lines(0.2):
                kind, same = ev.get("event"), ev.get("id") == src
                ms = (t - t0) * 1e3
                if kind == "worker.spawned" and same:
                    # a restart (a hung or crashed load) spawns again: the phases are the first worker's
                    rec.setdefault("spawned_ms", ms)
                    rec["pid"] = ev.get("pid")
                elif kind == "worker.ready" and same:
                    rec.setdefault("hello_ms", ms)
                elif kind == "worker.adopted" and same:
                    rec["spare"] = True
                    rec["pid"] = ev.get("pid")
                elif kind == "worker.restart" and same:
                    rec["restarts"] = rec.get("restarts", 0) + 1
                elif kind == "source.ready" and same:
                    rec["ready_ms"] = ms
                    break
                elif kind in ("source.error", "source.broken") and same:
                    rec["error"] = ev
                    return rec
                if time.monotonic() > deadline:
                    break
        if capture and "ready_ms" in rec:
            time.sleep(1.0)
            rec["capture"] = self.ctl.call("capture", {"target": src, "path": str(capture)}, timeout=20.0).get("path")
            if rec.get("pid") and (v := vram_mib(rec["pid"])) is not None:
                rec["vram_mib"] = v
        # a loaded machine can keep the loop busy for seconds right after a heavy build
        workers = self.ctl.call("probe", {"name": "workers", "args": {"log_tail": True}}, timeout=30.0)
        for w in workers.get("workers", []):
            if w.get("id") != src:
                continue
            if "ready_ms" not in rec:
                # what a load that never finished was doing
                rec["state"], rec["log_tail"] = w.get("state"), w.get("log_tail", [])[-15:]
                if rec.get("pid"):
                    status = Path(f"/proc/{rec['pid']}/status")
                    rec["proc"] = status.read_text().splitlines()[1:3] if status.exists() else None
            for line in w.get("log_tail", []):
                m = re.search(r"lwe: loaded .* in ([\d.]+) ms, built in ([\d.]+) ms", line)
                if m:
                    rec["load_ms"], rec["build_ms"] = float(m.group(1)), float(m.group(2))
                m = re.search(r"; preloaded, waited ([\d.]+) ms", line)
                if m:
                    rec["preload_wait_ms"] = float(m.group(1))
                m = re.search(r"gfx: context priority .* in ([\d.]+) ms", line)
                if m:
                    rec["egl_ms"] = float(m.group(1))
                m = re.search(r'(\{"timing":.*\})', line)
                if m:
                    t = json.loads(m.group(1))
                    rec["lwe_" + t.pop("timing")] = t
        return rec

    def prewarm(self, path, timeout=60.0):
        """Asks the player to build `path` ahead (`scene.prewarm`) and waits for the build's end: `{prewarm_ms (the
        ask to its end, the settle wait included), run_ms (the prewarm process), build_ms, warm}` or `{error}`."""
        for _ in self.sub.lines(0.05):
            pass
        t0 = time.monotonic()
        if not self.ctl.call("scene.prewarm", {"path": str(path)}).get("queued"):
            return {"error": "asked for already"}
        while time.monotonic() < t0 + timeout:
            for t, ev in self.sub.lines(0.2):
                if t > t0 + timeout:
                    # events that keep coming never stretch the deadline
                    break
                if ev.get("path") != str(path):
                    continue
                if ev.get("event") == "worker.prewarm_done":
                    return {"prewarm_ms": (t - t0) * 1e3, "run_ms": ev.get("ms"), "build_ms": ev.get("build_ms"),
                            "warm": ev.get("warm")}
                if ev.get("event") == "worker.prewarm_failed":
                    return {"error": ev.get("error")}
        return {"error": "no end within the timeout"}

    def destroy(self, rec):
        self.ctl.call("destroy", {"id": rec["src"]})
        pid = rec.get("pid")
        for _ in range(100):
            if not pid or not Path(f"/proc/{pid}").exists():
                break
            time.sleep(0.05)

    def quit(self):
        try:
            self.ctl.call("quit", timeout=5.0)
        except (OSError, RuntimeError):
            pass
        try:
            self.proc.wait(10)
        except subprocess.TimeoutExpired:
            os.killpg(self.proc.pid, signal.SIGKILL)
            self.proc.wait()
        self.log.close()
        shutil.rmtree(self.run, ignore_errors=True)


def spare_memory(pid):
    """The waiting spare's memory: smaps_rollup's Rss / Pss / Private_Dirty and nvidia-smi's MiB for `pid` (MiB)."""
    out = {"pid": pid}
    try:
        for line in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
            k, _, v = line.partition(":")
            if k in ("Rss", "Pss", "Private_Dirty"):
                out[k.lower() + "_mib"] = round(int(v.split()[0]) / 1024, 1)
    except OSError:
        pass
    if (v := vram_mib(pid)) is not None:
        out["vram_mib"] = v
    return out


def vram_mib(pid):
    """`pid`'s VRAM in nvidia-smi's process table (MiB), None when it isn't listed."""
    try:
        smi = subprocess.run(["nvidia-smi"], capture_output=True, text=True, timeout=10).stdout
    except (OSError, subprocess.TimeoutExpired):
        return None
    for line in smi.splitlines():
        f = line.strip("| ").split()
        if str(pid) in f and f[-1].endswith("MiB"):
            return float(f[-1][:-3])
    return None


def phases(rec):
    """The record's split: every phase in ms (None where the record lacks it)."""
    g = rec.get
    out = {
        "total": g("ready_ms"),
        "spawn": g("spawned_ms"),
        "exec_egl": (g("hello_ms") - g("spawned_ms")) if g("hello_ms") and g("spawned_ms") else None,
        "egl": g("egl_ms"),
        # a preloaded project loaded beside the EGL setup: only the wait for it follows the Start
        "load": g("load_ms") if g("preload_wait_ms") is None else g("preload_wait_ms"),
        "load_own": g("load_ms"),
        "build": g("build_ms"),
    }
    if g("restarts"):
        out["restarts"] = g("restarts")
    elif all(out[k] is not None for k in ("total", "spawn", "exec_egl", "load", "build")):
        out["after_build"] = out["total"] - out["spawn"] - out["exec_egl"] - out["load"] - out["build"]
    b = g("lwe_first_frame")
    if b:
        out["b_io"] = b["io"]
        out["b_shader_text"] = b["shader_text"]
        out["b_glsl"] = b["glsl"]
        out["b_gl_compile"] = b["gl_compile"]
        # the driver's part: pairs the build links first, and the ones it links again (one program per pass)
        out["b_gl_first"] = b["gl_compile_first"]
        out["b_gl_repeat"] = b["gl_compile_repeat"]
        out["b_programs"] = b["programs"]
        out["b_pairs"] = b["pairs"]
        out["b_texture"] = b["texture"] + b["texture_finish"]
        out["b_first_draw"] = b["first_draw"]
        out["b_other"] = b["build_total"] - sum(b[k] for k in ("io", "shader_text", "glsl", "gl_compile", "texture",
                                                               "texture_finish", "first_draw"))
    lo = g("lwe_load")
    if lo:
        out["l_project"] = lo["project_load"]
        out["l_io"] = lo["io"]
    return out


def first_round(a, bindir, out, r, records, core):
    """--first: per scene, a prime player, then `first` and `first_boot` on fresh players (module docs)."""
    for scene in a.scene:
        scene = Path(scene).resolve()
        priv = out / f"round{r}-{scene.name}"
        if priv.exists():
            raise SystemExit(f"{priv} exists: give a fresh --out")
        p = Player(bindir, priv, a.outputs)
        try:
            rec = p.apply(scene, a.timeout)
            rec.update(round=r, mode="prime", phases=phases(rec))
            records.write(json.dumps(rec) + "\n")
        finally:
            p.quit()
        for mode, cold in (("first", False), ("first_boot", True)):
            p = Player(bindir, priv, a.outputs)
            try:
                p.spare(a.spare)
                p.ctl.call("create", {"kind": "program", "id": "prog:main", "props": {
                    "items": [{"path": str(scene), "props": {"kind": "scene"}}], "interval_ms": 3600000}})
                time.sleep(a.gap)
                spare = None
                if a.spare:
                    spare = p.wait_spare()
                    if not spare:
                        print(f"round {r} {scene.name} {mode}: no spare within 20 s", file=sys.stderr)
                if cold and not a.keep_pages:
                    files = [bindir / "liascape-scene-worker", Path(p.check["assets_dir"])] + ([core] if core else [])
                    evict(files + [scene])
                rec = p.apply(scene, a.timeout)
                rec.update(round=r, mode=mode, phases=phases(rec), spare_ready=bool(spare))
                records.write(json.dumps(rec) + "\n")
                records.flush()
                print(f"round {r} {scene.name} {mode}: " + " ".join(
                    f"{k}={v:.0f}" for k, v in rec["phases"].items() if v is not None), file=sys.stderr)
            finally:
                p.quit()


def main():
    # a SIGTERM (a timeout, a VRAM watchdog) unwinds through `finally`, so the private serve and its workers quit too
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--scene", action="append", required=True)
    ap.add_argument("--rounds", type=int, default=3)
    ap.add_argument("--warm", type=int, default=3)
    ap.add_argument("--bin", default=str(CRATE / "target" / "release"))
    ap.add_argument("--out", default=f"/tmp/liascape-scene-load-{time.strftime('%Y%m%d-%H%M%S')}")
    ap.add_argument("--outputs", default="1920x1080@60")
    ap.add_argument("--timeout", type=float, default=30.0)
    ap.add_argument("--capture", action="store_true", help="a PNG of each load 1 s after its first frame, in <out>/captures")
    ap.add_argument("--spare", action="store_true", help="player.scene_spare on: each apply takes the spare worker")
    ap.add_argument("--gap", type=float, default=3.0, help="seconds from one apply's end to the next's start (both modes)")
    ap.add_argument("--keep-pages", action="store_true",
                    help="cold / boot drop nothing from the page cache (cold still empties both shader caches): no "
                         "disk reads, for a run while the machine is in use")
    ap.add_argument("--first", action="store_true",
                    help="the first scene of a fresh player whose rotation holds it (first, first_boot) instead")
    ap.add_argument("--prewarmed", action="store_true",
                    help="one `prewarmed` apply per round and scene after the warm ones (both caches emptied, the "
                         "player's prewarm run, then the apply; a player asks for a scene once per run)")
    ap.add_argument("--cold-caches", default="both", type=lambda v: v.split(","),
                    help="the cold variants, comma-separated: both (cold), nv (cold_nv), lwe (cold_lwe)")
    a = ap.parse_args()
    if not a.cold_caches or any(c not in COLD_MODES for c in a.cold_caches):
        raise SystemExit(f"--cold-caches takes {','.join(COLD_MODES)}")
    if any("steamcmd_workshop" in str(Path(s).resolve()) for s in a.scene):
        raise SystemExit("refusing the steamcmd cache: it is never test media")
    bindir = Path(a.bin).resolve()
    out = Path(a.out)
    if str(out.resolve()).startswith(str(CRATE.parent.parent.resolve()) + "/"):
        raise SystemExit("--out must be outside the repo")
    out.mkdir(parents=True, exist_ok=True)
    records = open(out / "records.jsonl", "a")
    core = core_of(bindir / "liascape-scene-worker")
    for r in range(a.rounds):
        if a.first:
            first_round(a, bindir, out, r, records, core)
            continue
        priv = out / f"round{r}"
        if priv.exists():
            raise SystemExit(f"{priv} exists: give a fresh --out")
        # a prewarm starts only on a VRAM reading: the real one for `--prewarmed`
        p = Player(bindir, priv, a.outputs, vram_probe="auto" if a.prewarmed else "none")
        p.spare(a.spare)
        files = [bindir / "liascape-scene-worker", Path(p.check["assets_dir"])] + ([core] if core else [])
        last = time.monotonic()
        try:
            for scene in a.scene:
                scene = Path(scene).resolve()
                colds = [(COLD_MODES[c], True) for c in a.cold_caches]
                plan = colds[:1] + [("warm", False)] * a.warm + colds[1:]
                plan += [("prewarmed", True)] * a.prewarmed + [("boot", True)]
                if a.spare or plan[0][0] != "cold":
                    # the spare only comes once a scene played; a partial cold variant first (`cold_nv`)
                    # needs the other cache full, which only an earlier apply fills
                    rec = p.apply(scene, a.timeout)
                    rec.update(round=r, mode="prime", phases=phases(rec))
                    records.write(json.dumps(rec) + "\n")
                    p.destroy(rec)
                    last = time.monotonic()
                for mode, cold in plan:
                    if mode.startswith("cold") or mode == "prewarmed":
                        # the first apply ever (or NVIDIA's / the core's part of it), for every scene
                        caches = {"nv": priv / "cache" / "nv", "lwe": priv / "cache" / "liascape" / "lwe-shaders"}
                        for name, d in caches.items():
                            if mode in ("cold", "prewarmed", f"cold_{name}"):
                                shutil.rmtree(d, ignore_errors=True)
                                d.mkdir(parents=True, exist_ok=True)
                        if a.spare:
                            # a spare started before the wipe may know the old cache: start one after it
                            p.respawn_spare()
                    # the same pause before every apply in both modes (a spare's refill waits 2 s after a take)
                    time.sleep(max(0.0, a.gap - (time.monotonic() - last)))
                    if a.spare:
                        pid = p.wait_spare()
                        if not pid:
                            print(f"round {r} {scene.name} {mode}: no spare within 20 s", file=sys.stderr)
                        elif mode == plan[0][0]:
                            time.sleep(2.0)  # settled: what it holds while it waits
                            mem = spare_memory(pid)
                            records.write(json.dumps({"round": r, "mode": "spare_idle", "scene": scene.name} | mem) + "\n")
                            print(f"round {r} spare idle: {mem}", file=sys.stderr)
                    if mode == "prewarmed":
                        # the player builds it hidden (its settle wait included), then the pages go as for
                        # `cold`: the apply is the scene's first, after a prewarm
                        pw = p.prewarm(scene)
                        records.write(json.dumps({"round": r, "mode": "prewarm", "scene": scene.name} | pw) + "\n")
                        print(f"round {r} {scene.name} prewarm: {pw}", file=sys.stderr)
                        if "error" in pw or pw.get("warm"):
                            # no full prewarm: a timed-out one may have left part of its work in the caches, so
                            # the apply is neither cold nor prewarmed: kept out of the summary, done anyway
                            # to refill the caches `boot` relies on
                            print(f"round {r} {scene.name}: no prewarm, apply not counted", file=sys.stderr)
                            mode = "prewarm_failed"
                    if cold and not a.keep_pages:
                        evict(files + [scene])
                    cap = None
                    if a.capture:
                        (out / "captures").mkdir(exist_ok=True)
                        cap = out / "captures" / f"{scene.name}-{mode}-{r}-{len(list((out / 'captures').iterdir()))}.png"
                    rec = p.apply(scene, a.timeout, cap)
                    rec.update(round=r, mode=mode, phases=phases(rec))
                    records.write(json.dumps(rec) + "\n")
                    records.flush()
                    print(f"round {r} {scene.name} {mode}: " + " ".join(
                        f"{k}={v:.0f}" for k, v in rec["phases"].items() if v is not None), file=sys.stderr)
                    p.destroy(rec)
                    last = time.monotonic()
        finally:
            p.quit()
    records.close()
    # medians per scene and mode
    recs = [json.loads(l) for l in open(out / "records.jsonl")]
    summary = {}
    for rec in recs:
        if rec["mode"] in ("prime", "spare_idle", "prewarm", "prewarm_failed"):
            continue
        key = f"{rec['scene']} {rec['mode']}"
        for k, v in rec["phases"].items():
            if v is not None:
                summary.setdefault(key, {}).setdefault(k, []).append(v)
    print(json.dumps({k: {p: round(statistics.median(v), 1) for p, v in d.items()} | {"n": len(d["total"])}
                      for k, d in summary.items() if "total" in d}, indent=1))


if __name__ == "__main__":
    main()
