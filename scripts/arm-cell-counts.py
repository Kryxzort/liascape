#!/usr/bin/env python3 -I
"""How many cells of other probes each arm of scripts/matrix-cells-for.sh makes a landing run.

Usage: scripts/arm-cell-counts.py [--check <cap>] [<repo root>]   prints `<cells> <probes> <arm's first file pattern>`, largest
first; --check prints each arm over the cap and each `runs` regex that matches no cell, and exits 1 on any.
A cell is a `cell(<name>, …)` call (`run(…)` in probe-recover.js) in app/shell/probe-*.js (the name is what --only matches); a name with `${…}`
placeholders (a mode, a size, a scene) counts twice, its two variants, so the count is a floor for a loop of more.
A `runs <probe>` with no cells counts every cell of the probe; `probe "$f"` arms (the probe itself edited) are left
out: the landing runs an edited probe whole whatever its size. Guard: scripts/test-land-agent.sh § 5c (the cap)."""
import glob, os, re, sys

args = sys.argv[1:]
cap = None
if args[:1] == ["--check"]: cap = int(args[1]); args = args[2:]
root = args[0] if args else os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
_names = {}

def names(probe):
    """The cell names of a probe: one list per cell call site, its variants (a template's placeholders: two)."""
    if probe in _names: return _names[probe]
    text = open(os.path.join(root, "app/shell", probe)).read()
    out = []
    # the function that prints PASS / FAIL for a name: `cell`, or `run` where a probe defines it so (probe-recover.js)
    fns = "cell|run" if re.search(r"const run = async \(name", text) else "cell"
    for m in re.finditer(r"\b(?:" + fns + r")\(\s*(?:\"([^\"]*)\"|'([^']*)'|`((?:[^`\\]|\\.)*)`)", text):
        s = next(g for g in m.groups() if g is not None)
        variants = []
        for i in (0, 1):
            def fill(p):
                e = p.group(1)
                t = re.fullmatch(r"[^?]*\?\s*(\"[^\"]*\"|'[^']*')\s*:\s*(\"[^\"]*\"|'[^']*')\s*", e)
                return t.group(1 + i)[1:-1] if t else f"X{i}"
            variants.append(re.sub(r"\$\{([^}]*)\}", fill, s))
        out.append(sorted(set(variants)))
    _names[probe] = out
    return out

def count(probe, rx):
    """The cell names of the probe the regex matches (all of them when rx is None)."""
    return {n for site in names(probe) for n in site if rx is None or re.search(rx, n)}

def arms():
    src = open(os.path.join(root, "scripts/matrix-cells-for.sh")).read()
    body = src.split('case "$f" in', 1)[1].split("\n  esac", 1)[0]
    for chunk in body.split(";;"):
        lines = [l for l in chunk.split("\n") if not l.lstrip().startswith("#")]
        text = "\n".join(lines).replace("\\\n", "")
        if ")" not in text: continue
        head, rest = text.split(")", 1)
        yield head.strip().split("|")[0], rest

bad = []

def arm_counts():
    for head, rest in arms():
        per = {}
        for m in re.finditer(r"\bruns (probe-[\w-]+\.js)(?: ('[^']*'|[^\s;'\"]+))?", rest):
            probe, rx = m.group(1), m.group(2)
            rx = rx.strip("'") if rx else None
            got = count(probe, rx)
            if not got: bad.append(f"{head}: {probe} {rx!r} matches no cell")
            if per.get(probe) is None and probe in per: continue   # already whole
            per[probe] = None if rx is None else (per.get(probe) or set()) | got
            if rx is None: per[probe] = None
        total = 0; detail = []
        for probe, got in per.items():
            n = len(count(probe, None)) if got is None else len(got)
            total += n; detail.append(f"{probe[6:-3]}={n}")
        if per: yield total, " ".join(detail), head

if __name__ == "__main__":
    rows = sorted(arm_counts(), key=lambda r: -r[0])
    if cap is None:
        for total, detail, head in rows: print(total, detail, head, sep="\t")
    else:
        bad += [f"{head}: {total} cells of other probes ({detail}), more than {cap}" for total, detail, head in rows if total > cap]
        print("\n".join(bad)); sys.exit(1 if bad else 0)
