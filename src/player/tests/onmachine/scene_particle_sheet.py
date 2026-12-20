#!/usr/bin/env python3
"""A particle sprite sheet's speed over its particle's lifetime, ours against real Wallpaper Engine: a bird fountain.

    python3 -I src/player/tests/onmachine/scene_particle_sheet.py variant OUT_DIR [MULTIPLIER]
    python3 -I src/player/tests/onmachine/scene_particle_sheet.py frames DIR|PNG… [--multiplier M]
    python3 -I src/player/tests/onmachine/scene_particle_sheet.py sheet OUT.png

WE plays a sequence sheet over each particle's lifetime, `sequencemultiplier` times, the sheet's own frame times
ignored (docs/player/spikes/we-lwe-gap-audit.md row P9): frame = floor(frac(age / life * multiplier) * frames). WE's
particles are unseeded, so a library scene's frames can't show a sheet's speed; this fountain can. `variant` writes a
private copy of 2679248947 (never into the Workshop folder) with only its birds system, made a fixed fountain: one
bird per 2/15 s from one point at 1800, 1080 px/s under gravity 1200 px/s², no drag, size 440 (a 220 px quad), white,
every bird living 1.8 s, the scene's 16-frame flapping sheet (128 × 120, 1/16 s a frame), over its background at alpha 0.3 on a black
clear colour. A bird's age is (x − x0) / 1800 exactly (no drag, no x gravity). `frames` finds each bird, matches it
against the sheet's 16 frames (decoded from the item's .tex) and fits the frame's rate over the age:
    WE's rule: 16 / 1.8 * M frames a second (8.9 at M 1, 26.7 at M 3)
    the sheet's own clock (frame times × M): 16 * M a second (16, 48)
WE and ours:
    scripts/dev/we-ref-capture.sh <variant dir> --times 2,3,4,5 --docs - --tag sheetM
    liascape-scene-worker --lwe-smoke <variant dir> --assets <WE assets> --out DIR --shots 2,3,4,5 \\
        --shot-width 1920 --seconds 5
"""

import json
import os
import shutil
import struct
import sys
from pathlib import Path

import cv2
import numpy as np

sys.dont_write_bytecode = True  # no __pycache__ in the tree
REPO = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(REPO / "scripts" / "dev"))

ITEM = Path.home() / ".local/share/Steam/steamapps/workshop/content/431960/2679248947"
SYSTEM = "particles/workshop/2626112187/birds.json"
SHEET = "materials/workshop/2626112187/particle/birds_128x120x16.tex"
X0, Y0, VX, VY, G, LIFE, SIZE, RATE = 400.0, 600.0, 1800.0, 1080.0, 1200.0, 1.8, 440.0, 7.5
QUAD = SIZE / 2  # a sprite particle's quad side is half its size (measured: ours and WE draw the same)
CANVAS_W, CANVAS_H = 3840.0, 2160.0
THRESHOLD = 110  # above the background at alpha 0.3, below a white bird


def lz4_block(src, size):
    out = bytearray()
    i = 0
    while i < len(src):
        tok = src[i]
        i += 1
        n = tok >> 4
        if n == 15:
            while True:
                b = src[i]
                i += 1
                n += b
                if b != 255:
                    break
        out += src[i:i + n]
        i += n
        if i >= len(src) or len(out) >= size:
            break
        off = src[i] | src[i + 1] << 8
        i += 2
        m = tok & 15
        if m == 15:
            while True:
                b = src[i]
                i += 1
                m += b
                if b != 255:
                    break
        m += 4
        start = len(out) - off
        for k in range(m):
            out.append(out[start + k])
    return bytes(out)


def sheet_frames():
    """The 16 frames' alpha, as float32 arrays, read from the item's .tex (RGBA8888, LZ4, TEXS0003)."""
    import we_ref_tool as T  # noqa: E402  (scripts/dev)

    _, files = T.read_pkg(str(ITEM / "scene.pkg"))
    b = dict(files)[SHEET]
    assert b[:8] == b"TEXV0005" and b[9:17] == b"TEXI0001" and b[46:54] == b"TEXB0003", "unexpected .tex layout"
    fmt, _flags, tw, th, iw, ih, _ = struct.unpack_from("<7I", b, 18)
    assert fmt == 0, f"format {fmt}, not RGBA8888"
    p = 63
    nimg, _fif = struct.unpack_from("<Ii", b, 55)
    assert nimg == 1
    _mips, w, h, comp, usize, csize = struct.unpack_from("<6I", b, p)
    p += 24
    data = b[p:p + csize]
    p += csize
    px = lz4_block(data, usize) if comp else data
    img = np.frombuffer(px[:w * h * 4], np.uint8).reshape(h, w, 4)
    assert b[p:p + 8] == b"TEXS0003", b[p:p + 8]
    p += 9
    n, fw, fh = struct.unpack_from("<3I", b, p)
    p += 12
    frames = []
    for _ in range(n):
        _idx, _ft, x, y, w1, _w2, _h2, h1 = struct.unpack_from("<I7f", b, p)
        p += 32
        x0, y0 = int(round(x)), int(round(y))
        frames.append(img[y0:y0 + int(round(h1)), x0:x0 + int(round(w1)), 3].astype(np.float32) / 255.0)
    return frames


MARKER = ".liascape-sheet-variant"  # written into each variant: only a folder carrying it is ever replaced


def prepare_out(out, item):
    """The variant's folder, cleared for a new copy. Refuses the item itself, any folder holding it or inside it, the
    Workshop folder, and any existing folder this script didn't make (no marker): never a recursive delete of
    something it doesn't own."""
    out = Path(out).expanduser().resolve()
    item = Path(item).expanduser().resolve()
    if out == item or out in item.parents or item in out.parents or "workshop/content" in str(out):
        sys.exit(f"scene_particle_sheet: refusing {out}: it is, holds or sits in the item or the Workshop folder")
    if out.exists():
        if (out / MARKER).is_file():
            shutil.rmtree(out)
        elif out.is_dir() and not any(out.iterdir()):
            out.rmdir()
        else:
            sys.exit(f"scene_particle_sheet: refusing {out}: it exists and isn't a variant this script made")
    return out


def variant(out, mult):
    import we_ref_tool as T  # noqa: E402  (scripts/dev)

    out = prepare_out(out, ITEM)
    shutil.copytree(ITEM, out)
    (out / MARKER).write_text("a private variant of %s written by scene_particle_sheet.py\n" % ITEM.name)
    version, files = T.read_pkg(str(out / "scene.pkg"))
    d = dict(files)
    scene = json.loads(d["scene.json"].decode("utf-8-sig"))
    scene["general"].update(clearcolor="0.00000 0.00000 0.00000", bloom=False, cameraparallax=False)
    for o in scene["objects"]:
        if o.get("id") == 7377:  # the birds
            o.update(angles="0.00000 0.00000 0.00000", scale="1.00000 1.00000 1.00000",
                     origin=f"{X0:.5f} {Y0:.5f} 0.00000", instanceoverride={"id": 7379}, visible=True)
        elif o.get("id") == 19:  # the background
            o["alpha"] = 0.3
        elif o.get("id") is not None and any(k in o for k in ("image", "particle", "text", "sound")):
            o["visible"] = False
    d[SYSTEM] = json.dumps({
        "emitter": [{"id": 6, "name": "boxrandom", "origin": "0 0 0", "distancemax": "0 0 0", "rate": RATE}],
        "initializer": [{"id": 2, "name": "lifetimerandom", "min": LIFE, "max": LIFE},
                        {"id": 3, "name": "sizerandom", "min": SIZE, "max": SIZE},
                        {"id": 4, "name": "velocityrandom", "min": f"{VX:g} {VY:g} 0", "max": f"{VX:g} {VY:g} 0"},
                        {"id": 5, "name": "colorrandom", "min": "255 255 255", "max": "255 255 255"}],
        "material": "materials/workshop/2626112187/particle/halo_2.json",
        "maxcount": 100,
        "operator": [{"id": 7, "name": "movement", "gravity": f"0 {-G:g} 0", "drag": 0}],
        "renderer": [{"id": 1, "name": "sprite"}],
        "sequencemultiplier": mult,
        "starttime": 0,
    }).encode()
    d["scene.json"] = json.dumps(scene, ensure_ascii=False, indent="\t").encode()
    T.write_pkg(str(out / "scene.pkg"), version, [(n, d[n]) for n, _ in files])
    print(out)


def templates(quad_px, flip):
    """Each sheet frame stretched over the particle's square quad, at its on-screen size."""
    q = max(1, round(quad_px))
    return [cv2.resize(f[::-1] if flip else f, (q, q), interpolation=cv2.INTER_AREA) for f in sheet_frames()]


def birds(png):
    """(age, crop around the quad centre, scale) of each bird, canvas units (y up)."""
    im = cv2.imread(str(png), cv2.IMREAD_GRAYSCALE).astype(np.float32)
    s = CANVAS_W / im.shape[1]
    mask = (im > THRESHOLD).astype(np.uint8)
    blob = cv2.dilate(mask, np.ones((5, 5), np.uint8))
    n, lab, stats, cent = cv2.connectedComponentsWithStats(blob, connectivity=8)
    out = []
    half = int(round(QUAD / s * 0.75))
    for i in range(1, n):
        if stats[i][4] < 12:
            continue
        cx, cy = cent[i]
        # the quad centre sits on the parabola: find the age whose point is nearest the blob
        ages = np.linspace(0, LIFE, 3601)
        xs = (X0 + VX * ages) / s
        ys = (CANVAS_H - (Y0 + VY * ages - 0.5 * G * ages * ages)) / s
        k = int(np.argmin((xs - cx) ** 2 + (ys - cy) ** 2))
        if (xs[k] - cx) ** 2 + (ys[k] - cy) ** 2 > (QUAD / s) ** 2:
            continue
        x, y = int(round(xs[k])), int(round(ys[k]))
        if x - half < 0 or y - half < 0 or x + half >= im.shape[1] or y + half >= im.shape[0]:
            continue
        crop = np.clip((im[y - half:y + half + 1, x - half:x + half + 1] - 77) / (255 - 77), 0, 1)
        out.append((float(ages[k]), crop, s))
    return out


def best_frame(crop, tpls):
    """The frame whose template correlates best with the crop, searched over small shifts."""
    best, bi = -2.0, -1
    for i, t in enumerate(tpls):
        if t.shape[0] > crop.shape[0] or t.shape[1] > crop.shape[1]:
            continue
        r = cv2.matchTemplate(crop.astype(np.float32), t.astype(np.float32), cv2.TM_CCOEFF_NORMED)
        v = float(r.max())
        if v > best:
            best, bi = v, i
    return bi, best


def fit_rate(pts, nframes=16):
    """(rate, phase, agreement): the rate (frames / s) and phase whose floor(rate·age + phase) mod 16 matches the most
    matched frames within one frame (ties: the most exactly)."""
    a = np.array([p[0] for p in pts])
    f = np.array([p[1] for p in pts])
    best, key = (0.0, 0.0, -1.0), (-1.0, -1.0)
    for rate in np.arange(1.0, 60.0, 0.05):
        for ph in np.arange(0, 1, 0.05):
            pred = np.floor(rate * a + ph) % nframes
            d = np.minimum((pred - f) % nframes, (f - pred) % nframes)
            k = (float(np.mean(d <= 1)), float(np.mean(d == 0)))
            if k > key:
                best, key = (float(rate), float(ph), k[0]), k
    return best


def frames_cmd(paths, mult):
    pngs = []
    for a in paths:
        p = Path(a).expanduser()
        pngs += sorted(p.rglob("*.png")) if p.is_dir() else [p]
    found = [(p, birds(p)) for p in pngs]
    scale = next((b[0][2] for _, b in found if b), None)
    if scale is None:
        print(json.dumps({"error": "no birds"}))
        return 2
    rule = 16 / LIFE * mult
    pts_all = []
    for flip, k in [(f, k) for f in (False, True) for k in (0.8, 0.9, 1.0, 1.1, 1.2)]:
        tpls = templates(QUAD / scale * k, flip)
        pts = []
        for p, bs in found:
            for age, crop, _ in bs:
                fi, score = best_frame(crop, tpls)
                pts.append((age, fi, score, str(p)))
        pts_all.append((float(np.mean([q[2] for q in pts])), flip, k, pts))
    _, flip, k, pts = max(pts_all, key=lambda e: e[0])
    rate, ph, agree = fit_rate(pts)
    a = np.array([q[0] for q in pts])
    f = np.array([q[1] for q in pts])
    pred = np.floor(np.mod(a / LIFE * mult, 1.0) * 16)
    d = np.minimum((pred - f) % 16, (f - pred) % 16)
    own = np.floor(a * 16 * mult) % 16  # the sheet's own clock: 1/16 s a frame, times the multiplier
    do = np.minimum((own - f) % 16, (f - own) % 16)
    print(json.dumps({"frames_read": len(pngs), "birds": len(pts), "flip": flip, "quad_scale": k,
                      "match_mean": round(float(np.mean([q[2] for q in pts])), 3),
                      "fit_rate": round(rate, 2), "fit_phase": round(ph, 2), "fit_agree": round(agree, 3),
                      "rule_rate": round(rule, 2), "rule_exact": round(float(np.mean(d == 0)), 3),
                      "rule_within1": round(float(np.mean(d <= 1)), 3),
                      "own_clock_rate": 16 * mult, "own_clock_within1": round(float(np.mean(do <= 1)), 3)}))
    return 0


def main(argv):
    if len(argv) >= 2 and argv[0] == "variant":
        variant(argv[1], float(argv[2]) if len(argv) > 2 else 1.0)
        return 0
    if len(argv) >= 2 and argv[0] == "sheet":
        fr = sheet_frames()
        cv2.imwrite(argv[1], (np.hstack([np.pad(f, 2) for f in fr]) * 255).astype(np.uint8))
        print(argv[1], len(fr), fr[0].shape)
        return 0
    if len(argv) >= 2 and argv[0] == "frames":
        mult = 1.0
        args = list(argv[1:])
        if "--multiplier" in args:
            i = args.index("--multiplier")
            mult = float(args[i + 1])
            del args[i:i + 2]
        return frames_cmd(args, mult)
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
