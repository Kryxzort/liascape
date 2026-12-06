#!/usr/bin/env python3 -I
"""How many cells of other probes each arm of scripts/matrix-cells-for.sh makes a landing run.

Usage: scripts/arm-cell-counts.py [--check <cap>] [<repo root>]   prints `<cells> <probes> <arm's first file pattern>`, largest
first; --check prints each arm over the cap and each `runs` regex that matches no cell, and exits 1 on any.
A cell is a `cell(<name>, …)` call (`run(…)` in probe-recover.js) in app/shell/probe-*.js; its name is what --only matches. A
name with `${…}` placeholders is every cell its loops make, listed by name: a `cond ? "a" : "b"` two; a
`for (const x of [..])` the literal array's values (or those of a `const NAME = [..]` it names); a parameter of the helper
the cell sits in, as many as there are calls to that helper; anything else UNKNOWN stand-ins (a bound, never fewer than
the loop makes in the probes read so far). Placeholders bound by one loop (a `[w, h]` pair) vary together. A `runs` regex
counts the concrete names it matches.
A `runs <probe>` with no cells counts every cell of the probe; `probe "$f"` arms (the probe itself edited) are left out: the
landing runs an edited probe whole whatever its size. Guard: scripts/test-land-agent.sh § 5c (the cap)."""
import itertools, json, os, re, sys

UNKNOWN = 4   # a placeholder whose values the probe's source doesn't list: a bound, never a count
args = sys.argv[1:]
cap = None
if args[:1] == ["--check"]: cap = int(args[1]); args = args[2:]
root = args[0] if args else os.path.join(os.path.dirname(os.path.abspath(__file__)), "..")
_names = {}
TERNARY = r"[^?]*\?\s*(\"[^\"]*\"|'[^']*')\s*:\s*(\"[^\"]*\"|'[^']*')\s*"

def elements(text, i):
    """The number of elements of the array literal whose '[' is at text[i] (0 when it isn't one)."""
    if text[i:i + 1] != "[": return 0
    depth, n, seen, quote, j = 0, 0, False, None, i
    while j < len(text):
        c = text[j]
        if quote:
            if c == "\\": j += 1
            elif c == quote: quote = None
        elif c in "\"'`": quote = c; seen = True
        elif c in "[({": depth += 1; seen = seen or depth > 1
        elif c in "])}":
            depth -= 1
            if depth == 0: return n + (1 if seen else 0)
        elif c == "," and depth == 1: n += 1
        elif not c.isspace(): seen = True
        j += 1
    return 0

def literal(text):
    """A JS array of strings, numbers, booleans and arrays as a Python list, or None."""
    t = re.sub(r"'([^'\"]*)'", r'"\1"', text)
    t = re.sub(r",\s*([\]}])", r"\1", t)
    try: return json.loads(t)
    except ValueError: return None

def source_values(text, expr):
    """The values a loop's source expression lists (`[..]`, or a `const NAME = [..]`), or None."""
    expr = expr.strip()
    m = re.fullmatch(r"(?:Object\.(?:keys|values|entries)\()?([A-Za-z_]\w*)\)?", expr)
    if m and not expr.startswith("["):
        d = re.search(r"\b(?:const|let) " + re.escape(m.group(1)) + r" = (\[)", text)
        if not d: return None
        expr = text[d.start(1):d.start(1) + elements_end(text, d.start(1))]
    if not expr.startswith("["): return None
    v = literal(expr)
    return v if isinstance(v, list) and v else None

def elements_end(text, i):
    """The length of the bracketed literal starting at text[i]."""
    depth, quote, j = 0, None, i
    while j < len(text):
        c = text[j]
        if quote:
            if c == "\\": j += 1
            elif c == quote: quote = None
        elif c in "\"'`": quote = c
        elif c in "[({": depth += 1
        elif c in "])}":
            depth -= 1
            if depth == 0: return j - i + 1
        j += 1
    return 0

def bind(header, value):
    """{variable: text} for one value of a `for (const <header> of …)` loop."""
    vs = [x.strip() for x in header.strip("[] ").split(",")] if header.strip().startswith("[") else [header.strip()]
    vals = value if header.strip().startswith("[") and isinstance(value, list) else [value]
    return {k: (str(x).lower() if isinstance(x, bool) else str(x)) for k, x in zip(vs, vals)}

def factor(text, lines, at, expr):
    """(key, [assignment, …]) of one placeholder at line `at`: one key is one loop (a [w, h] pair is one), its assignments the
    values it takes (`X0`, `X1` … where the source doesn't list them: UNKNOWN of them)."""
    if re.fullmatch(TERNARY, expr):
        t = re.fullmatch(TERNARY, expr)
        return ("ternary", at, expr), [{expr: t.group(1)[1:-1]}, {expr: t.group(2)[1:-1]}]
    v = re.match(r"[A-Za-z_]\w*", expr.strip())
    unknown = lambda name, n=UNKNOWN: [{name: f"X{i}"} for i in range(n)]
    if not v: return ("unknown", expr), unknown(expr)
    v = v.group(0)
    for k in range(at, max(at - 700, -1), -1):
        f = re.search(r"\bfor \((?:const|let) (.+?) of ", lines[k])
        if f and re.search(r"\b" + re.escape(v) + r"\b", f.group(1)):
            rest = lines[k][f.end():]
            depth, end = 1, len(rest)
            for j, c in enumerate(rest):
                depth += c in "([{"
                depth -= c in ")]}"
                if depth == 0: end = j; break
            vals = source_values(text, rest[:end])
            if vals is None: return ("for", k), unknown(v)
            return ("for", k), [bind(f.group(1), x) for x in vals]
        d = re.search(r"\bfunction (\w+)\(([^)]*)\)|\bconst (\w+) = (?:async )?\(([^)]*)\) =>", lines[k])
        if d and re.search(r"\b" + re.escape(v) + r"\b", d.group(2) or d.group(4) or ""):
            name = d.group(1) or d.group(3)
            calls = len(re.findall(r"\b" + re.escape(name) + r"\(", text)) - (1 if d.group(1) else 0)
            return ("fn", name), unknown(v, max(calls, 1))
    return ("unknown", v), unknown(v)

def names(probe):
    """The concrete cell names of each cell call site of the probe (a template's loops expanded)."""
    if probe in _names: return _names[probe]
    text = open(os.path.join(root, "app/shell", probe)).read()
    lines = text.split("\n")
    out = []
    # the function that prints PASS / FAIL for a name: `cell`, or `run` where a probe defines it so (probe-recover.js)
    fns = "cell|run" if re.search(r"const run = async \(name", text) else "cell"
    for m in re.finditer(r"\b(?:" + fns + r")\(\s*(?:\"([^\"]*)\"|'([^']*)'|`((?:[^`\\]|\\.)*)`)", text):
        s = next(g for g in m.groups() if g is not None)
        at = text.count("\n", 0, m.start())
        keys = {}
        for e in re.findall(r"\$\{([^}]*)\}", s):
            k, assigns = factor(text, lines, at, e)
            keys[k] = assigns
        found = set()
        for combo in itertools.product(*keys.values()):
            env = {}
            for a in combo: env.update(a)
            def fill(p):
                e = p.group(1)
                if e in env: return env[e]
                v = re.match(r"[A-Za-z_]\w*", e.strip())
                x = env.get(v.group(0), "X") if v else "X"
                return x.lower() if ".toLowerCase()" in e else x
            found.add(re.sub(r"\$\{([^}]*)\}", fill, s))
        out.append(sorted(found))
    _names[probe] = out
    return out

def count(probe, rx):
    """The cells (site, name) of the probe whose name the regex matches (all of them when rx is None)."""
    return {(i, n) for i, site in enumerate(names(probe)) for n in site if rx is None or re.search(rx, n)}

def size(probe, cells):
    return len(cells)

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
            if probe in per and per[probe] is None: continue   # already whole
            per[probe] = None if rx is None else (per.get(probe) or set()) | got
        total = 0; detail = []
        for probe, got in per.items():
            n = size(probe, count(probe, None) if got is None else got)
            total += n; detail.append(f"{probe[6:-3]}={n}")
        if per: yield total, " ".join(detail), head

if __name__ == "__main__":
    rows = sorted(arm_counts(), key=lambda r: -r[0])
    if cap is None:
        for total, detail, head in rows: print(total, detail, head, sep="\t")
    else:
        bad += [f"{head}: {total} cells of other probes ({detail}), more than {cap}" for total, detail, head in rows if total > cap]
        print("\n".join(bad)); sys.exit(1 if bad else 0)
