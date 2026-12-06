#!/usr/bin/env python3 -I
"""How many cells of other probes each arm of scripts/matrix-cells-for.sh makes a landing run.

Usage: scripts/arm-cell-counts.py [--check <cap>] [<repo root>]   prints `<cells> <probes> <arm's first file pattern>`, largest
first; --check prints each arm over the cap, each `runs` regex that matches no cell and each probe that can't list its cells,
and exits 1 on any.
A probe's cells are what `node app/shell/list-cells.js <probe>` prints: the concrete name of every cell the probe would run, from
the probe's own code (its setup against stubs, each cell function returning its name instead of running its body: see that file
and app/shell/cell-list.js), so a loop, a helper or a ternary needs no reading here. A `runs` regex counts the names it matches;
a `runs <probe>` with no regex counts every cell of the probe; `probe "$f"` arms (the probe itself edited) are left out: the
landing runs an edited probe whole whatever its size.
Fails closed: a probe that can't list (its setup fails, it makes cells in a loop over what only a running stack answers, it
never ends, the file is missing, `node` is not on the PATH) fails every arm that selects from it, naming the probe and why, with
or without --check. Never a guessed count. Guard: scripts/test-land-agent.sh § 5c (the cap)."""
import json, os, re, subprocess, sys
from concurrent.futures import ThreadPoolExecutor

args = sys.argv[1:]
cap = None
if args[:1] == ["--check"]: cap = int(args[1]); args = args[2:]
here = os.path.dirname(os.path.abspath(__file__))
root = args[0] if args else os.path.join(here, "..")
lister = os.path.join(here, "..", "app/shell/list-cells.js")
timeout = int(os.environ.get("LIASCAPE_LIST_CELLS_TIMEOUT", "30"))

def list_cells(probe):
    """(names, None) of the probe's cells, or (None, why) where it can't list them."""
    path = os.path.join(root, "app/shell", probe)
    try:
        r = subprocess.run(["node", lister, path], capture_output=True, text=True, timeout=timeout + 15,
                           env={**os.environ, "LIASCAPE_LIST_CELLS_TIMEOUT": str(timeout)})
    except FileNotFoundError: return None, "node is not on the PATH"
    except subprocess.TimeoutExpired: return None, f"no list within {timeout + 15} s"
    if r.returncode != 0:
        why = (r.stderr.strip().splitlines() or [f"exit {r.returncode}"])[-1]
        return None, why.removeprefix("list-cells: ").removeprefix(probe + ": ")
    try: names = json.loads(r.stdout)
    except ValueError: return None, "list-cells.js printed no JSON list"
    return (names, None) if isinstance(names, list) else (None, "list-cells.js printed no JSON list")

def arms():
    src = open(os.path.join(root, "scripts/matrix-cells-for.sh")).read()
    body = src.split('case "$f" in', 1)[1].split("\n  esac", 1)[0]
    for chunk in body.split(";;"):
        lines = [l for l in chunk.split("\n") if not l.lstrip().startswith("#")]
        text = "\n".join(lines).replace("\\\n", "")
        if ")" not in text: continue
        head, rest = text.split(")", 1)
        yield head.strip().split("|")[0], rest

RUNS = r"\bruns (probe-[\w-]+\.js)(?: ('[^']*'|[^\s;'\"]+))?"
bad = []

def arm_counts():
    table = list(arms())
    probes = sorted({m.group(1) for _, rest in table for m in re.finditer(RUNS, rest)})
    with ThreadPoolExecutor(max_workers=8) as ex: listed = dict(zip(probes, ex.map(list_cells, probes)))
    for head, rest in table:
        per = {}
        for m in re.finditer(RUNS, rest):
            probe, rx = m.group(1), m.group(2)
            rx = rx.strip("'") if rx else None
            names, why = listed[probe]
            if names is None:
                msg = f"{head}: {probe} can't list its cells ({why}): fix it or app/shell/list-cells.js; no count is guessed"
                if msg not in bad: bad.append(msg)
                continue
            got = {(i, n) for i, n in enumerate(names) if rx is None or re.search(rx, n)}
            if not got: bad.append(f"{head}: {probe} {rx!r} matches no cell")
            if probe in per and per[probe] is None: continue   # already whole
            per[probe] = None if rx is None else (per.get(probe) or set()) | got
        total = 0; detail = []
        for probe, got in per.items():
            n = len(listed[probe][0]) if got is None else len(got)
            total += n; detail.append(f"{probe[6:-3]}={n}")
        if per: yield total, " ".join(detail), head

if __name__ == "__main__":
    rows = sorted(arm_counts(), key=lambda r: -r[0])
    if cap is None:
        for total, detail, head in rows: print(total, detail, head, sep="\t")
        if bad: print("\n".join(bad), file=sys.stderr); sys.exit(1)
    else:
        bad += [f"{head}: {total} cells of other probes ({detail}), more than {cap}" for total, detail, head in rows if total > cap]
        print("\n".join(bad)); sys.exit(1 if bad else 0)
