#!/usr/bin/env python3 -I
"""How many cells of other probes each arm of scripts/matrix-cells-for.sh makes a landing run.

Usage: scripts/arm-cell-counts.py [--check <cap>] [<repo root>]   prints `<cells> <probes> <arm's first file pattern>`, largest
first; --check prints each arm over the cap and each `runs` regex that matches no cell, and exits 1 on any.
A cell is a `cell(<name>, …)` call (`run(…)` in probe-recover.js) in app/shell/probe-*.js; its name is what --only matches,
read as string / template literals and bare identifiers joined by `+` (any other first argument leaves the probe unresolved).
A name with `${…}` placeholders is every cell its loops make, listed by name. A placeholder is a bare identifier (or its
`.toLowerCase()` / `.toUpperCase()`) a loop or helper binds, or `cond ? A : B` over string literals and such identifiers
(the condition is dropped: a superset, so it counts over, never under). A `for (const x of [..] or ([..]))` lists the
literal array's values (or those of a `const NAME = [..]` it names, `NAME[i]` all of an object's lists, an environment-named
list none, `Object.keys(OBJ)` the keys of an object literal; `Object.values` / `.entries` are not read); a parameter of the helper the cell sits in the literals its calls pass (or `const x = P.key` of it, P naming
`const OBJ = { key: "…" }`). Placeholders bound by one loop (a `[w, h]` pair) vary together. A `runs` regex counts the
concrete names it matches.
Anything else fails closed: a placeholder like `${k + 1}` or a call, a helper naming a cell with two parameters, a loop whose
values the source doesn't list. A probe with any such template can't be selected from (not by a regex, not whole): --check
fails every arm that selects from it, naming the probe and the template. Never a guessed count or name.
A `runs <probe>` with no cells counts every cell of the probe; `probe "$f"` arms (the probe itself edited) are left out: the
landing runs an edited probe whole whatever its size. Guard: scripts/test-land-agent.sh § 5c (the cap)."""
import itertools, json, os, re, sys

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

def declaration(text, name, tail):
    """The match of `const NAME = <tail>`, or None where NAME isn't declared that way or is declared more than once in the
    probe (which one a loop means is then unknown: ambiguous, never picked)."""
    if len(re.findall(r"\b(?:const|let|var)\s+" + re.escape(name) + r"\s*=", text)) != 1: return None
    return re.search(r"\b(?:const|let|var)\s+" + re.escape(name) + r"\s*=\s*" + tail, text)

def literal_object(text):
    """A JS object of arrays as a Python dict, or None."""
    t = re.sub(r"([{,]\s*)([A-Za-z_]\w*)\s*:", r'\1"\2":', re.sub(r"'([^'\"]*)'", r'"\1"', text))
    t = re.sub(r",\s*([\]}])", r"\1", t)
    try: v = json.loads(t)
    except ValueError: return None
    return v if isinstance(v, dict) else None

def source_values(text, expr):
    """The values a loop's source expression lists (`[..]`, or a `const NAME = [..]`), or None."""
    expr = expr.strip()
    while expr.startswith("(") and elements_end(expr, 0) == len(expr): expr = expr[1:-1].strip()
    # a list the environment names (`(E.X || "").split(",").filter(Boolean)`): empty in every run that doesn't set the variable,
    # and no landing sets it (it asks for screenshots)
    if re.fullmatch(r'\(E\.\w+ \|\| ""\)\.split\([^)]*\)(?:\.filter\(Boolean\))?', expr): return []
    # `const NAME = { a: [..], b: [..] }` indexed by something: the values of every list (a superset of the one indexed)
    m = re.fullmatch(r"([A-Za-z_]\w*)\[[A-Za-z_]\w*\]", expr)
    if m:
        d = declaration(text, m.group(1), r"\{")
        if not d: return None
        body = text[d.end() - 1:d.end() - 1 + elements_end(text, d.end() - 1)]
        obj = literal_object(body)
        if not obj: return None
        out = []
        for lst in obj.values():
            if not isinstance(lst, list): return None
            out += [x for x in lst if x not in out]
        return out or None
    # Object.keys of an object literal: its top-level keys, in order; Object.values / .entries and a computed object are not read
    ok = re.fullmatch(r"Object\.keys\(([A-Za-z_]\w*)\)", expr)
    if ok:
        d = declaration(text, ok.group(1), r"\{")
        if not d: return None
        keys = []
        for part in split_args(text[d.end():]):
            k = re.match(r"\s*(?:\"([^\"]*)\"|'([^']*)'|([A-Za-z_]\w*))\s*(?::|\(|$)", part)
            if not k: return None
            keys.append(next(g for g in k.groups() if g is not None))
        return keys or None
    m = re.fullmatch(r"([A-Za-z_]\w*)", expr)
    if m and not expr.startswith("["):
        d = declaration(text, m.group(1), r"(\[)")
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

def split_args(text, upto=None):
    """The top-level comma-separated parts of an argument list, the first `upto + 1` of them (all when None): reading stops
    there, so a regex literal or comment later in the call can't unbalance it."""
    parts, depth, quote, cur, j = [], 0, None, "", 0
    while j < len(text):
        c = text[j]
        if quote:
            cur += c
            if c == "\\": cur += text[j + 1:j + 2]; j += 1
            elif c == quote: quote = None
        elif c in "\"'`": quote = c; cur += c
        elif c in "([{": depth += 1; cur += c
        elif c in ")]}":
            if depth == 0: break
            depth -= 1; cur += c
        elif c == "," and depth == 0:
            parts.append(cur); cur = ""
            if upto is not None and len(parts) > upto: return parts
        else: cur += c
        j += 1
    return parts + ([cur] if cur.strip() else [])

def prop_of(text, ident, prop):
    """The string `prop: "…"` among the first properties of the object literal `const ident = { … }`, or None."""
    d = declaration(text, ident, r"\{")
    m = d and re.search(r"\b" + re.escape(prop) + r": \"([^\"$]*)\"", text[d.end():d.end() + 200])
    return m.group(1) if m else None

def call_values(text, name, params, v, is_function, prop=None):
    """The literal values the calls of a helper pass for its parameter `v` (the `prop` of the object a call names, when set),
    or None where a call passes anything else."""
    names_ = [re.split(r"[=\s]", x.strip())[0] for x in split_args(params)]
    if v not in names_: return None
    idx, out = names_.index(v), []
    for m in re.finditer(r"\b" + re.escape(name) + r"\s*\(", text):
        if is_function and text[max(0, m.start() - 9):m.start()] == "function ": continue
        if "//" in text[text.rfind("\n", 0, m.start()) + 1:m.start()]: continue   # a mention in a comment
        args = split_args(text[m.end():], idx)
        arg = args[idx].strip() if idx < len(args) else ""
        if prop:
            got = prop_of(text, arg, prop) if re.fullmatch(r"[A-Za-z_]\w*", arg) else None
            if got is None: return None
            out.append(got)
            continue
        lit = re.fullmatch(r"\"([^\"$]*)\"|'([^'$]*)'|`([^`$]*)`|(-?\d+(?:\.\d+)?)", arg)
        if not lit: return None
        out.append(next(g for g in lit.groups() if g is not None))
    return out or None

def factor(text, lines, at, expr):
    """(key, [assignment, …]) of one placeholder at line `at`: one key is one loop (a [w, h] pair is one), its assignments the
    values it takes; None where the source doesn't list them."""
    expr = expr.strip()
    # `cond ? A : B`, each branch a string literal or a bound identifier: every value either can take (correlation with the
    # condition is dropped, so the names are a superset: counts over, never under)
    t = re.fullmatch(r"([^?]+)\?\s*(\"[^\"]*\"|'[^']*'|[A-Za-z_]\w*)\s*:\s*(\"[^\"]*\"|'[^']*'|[A-Za-z_]\w*)", expr)
    if t:
        vals = []
        for br in (t.group(2), t.group(3)):
            if br[0] in "\"'": got = [br[1:-1]]
            else:
                _, assigns = factor(text, lines, at, br)
                if assigns is None: return ("unresolved", expr), None
                got = [a[br] for a in assigns if br in a]
            vals += [x for x in got if x not in vals]
        return ("ternary", at, expr), [{expr: x} for x in vals]
    # a bare identifier a loop, helper or alias binds, or its `.toLowerCase()` / `.toUpperCase()`; `k + 1`, other calls and
    # member accesses are not read
    m = re.fullmatch(r"([A-Za-z_]\w*)(?:\.(?:toLowerCase|toUpperCase)\(\))?", expr)
    if not m: return ("unresolved", expr), None
    v = want = m.group(1)
    prop = None   # `const v = P.prop` makes the helper's parameter P what the placeholder varies with
    for k in range(at, max(at - 700, -1), -1):
        a = re.search(r"\bconst " + re.escape(want) + r" = ([A-Za-z_]\w*)\.([A-Za-z_]\w*);", lines[k])
        if a and prop is None: want, prop = a.group(1), a.group(2)
        f = re.search(r"\bfor \((?:const|let) (.+?) of ", lines[k])
        if f and re.search(r"\b" + re.escape(want) + r"\b", f.group(1)):
            rest = lines[k][f.end():] + "\n" + "\n".join(lines[k + 1:k + 8])   # the source may run over a few lines
            depth, end = 1, len(rest)
            for j, c in enumerate(rest):
                depth += c in "([{"
                depth -= c in ")]}"
                if depth == 0: end = j; break
            vals = source_values(text, rest[:end])
            return ("for", k), None if vals is None else [bind(f.group(1), x) for x in vals]
        d = re.search(r"\bfunction (\w+)\(([^)]*)\)|\bconst (\w+) = (?:async )?\(([^)]*)\) =>", lines[k])
        if d and re.search(r"\b" + re.escape(want) + r"\b", d.group(2) or d.group(4) or ""):
            name = d.group(1) or d.group(3)
            vals = call_values(text, name, d.group(2) or d.group(4), want, bool(d.group(1)), prop)
            return ("fn", name), None if vals is None else [{v: x} for x in vals]
    return ("unresolved", v), None

def names(probe):
    """The concrete cell names of each cell call site of the probe (a template's loops expanded)."""
    if probe in _names: return _names[probe]
    text = open(os.path.join(root, "app/shell", probe)).read()
    lines = text.split("\n")
    out = []
    # the function that prints PASS / FAIL for a name: `cell`, or `run` where a probe defines it so (probe-recover.js)
    # (probe-select.js has both: its `cell` queues, its `run` is only the loop that runs the queue)
    fns = "run" if re.search(r"const run = async \(name", text) and not re.search(r"\bconst cell = ", text) else "cell"
    for m in re.finditer(r"(?<![\w.$])" + fns + r"\s*\(\s*", text):
        at = text.count("\n", 0, m.start())
        if "//" in text[text.rfind("\n", 0, m.start()) + 1:m.start()]: continue   # a mention in a comment
        # the name: string literals, template literals and bare identifiers joined by `+`; the identifiers are placeholders like
        # any other (a helper's parameter, a loop's variable). Anything else makes the probe unresolved.
        arg = (split_args(text[m.end():], 0) or [""])[0].strip()
        tok = r"\"(?:[^\"\\]|\\.)*\"|'(?:[^'\\]|\\.)*'|`(?:[^`\\]|\\.)*`|[A-Za-z_]\w*"
        if not re.fullmatch(f"(?:{tok})(?:\\s*\\+\\s*(?:{tok}))*", arg):
            out.append(([], f"{fns}({arg[:50]}…)"))
            continue
        s = "".join(t[1:-1] if t[0] in "\"'`" else "${" + t + "}" for t in re.findall(tok, arg))
        keys, open_ = {}, False
        for e in re.findall(r"\$\{([^}]*)\}", s):
            k, assigns = factor(text, lines, at, e)
            if k in keys and k[0] == "fn": assigns = None   # two parameters of one helper: the calls' pairs aren't kept
            if assigns is None:   # a stand-in name, flagged: an arm selecting it fails --check
                open_ = True
                v = re.match(r"[A-Za-z_]\w*", e.strip())
                assigns = [{v.group(0) if v else e: "X"}]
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
                return x.lower() if ".toLowerCase()" in e else x.upper() if ".toUpperCase()" in e else x
            found.add(re.sub(r"\$\{([^}]*)\}", fill, s))
        out.append((sorted(found), s if open_ else None))
    _names[probe] = out
    return out

def count(probe, rx):
    """The cells (site, name) of the probe whose name the regex matches (all of them when rx is None)."""
    return {(i, n) for i, (site, _) in enumerate(names(probe)) for n in site if rx is None or re.search(rx, n)}

def unresolved(probe):
    """The templates of the probe whose cells the source doesn't list: a probe with any can't be selected from, whatever the
    regex (never a proof that it misses them)."""
    return sorted({t for _, t in names(probe) if t})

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
            bad.extend(f"{head}: {probe} selects `{t}`, whose values the probe's source doesn't list: name explicit cells, or teach scripts/arm-cell-counts.py"
                       for t in unresolved(probe) if f"{head}: {probe} selects `{t}`" not in " ".join(bad))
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
