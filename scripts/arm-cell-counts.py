#!/usr/bin/env -S python3 -I
"""How many cells of other probes each arm of scripts/matrix-cells-for.sh makes a landing run.

Usage: scripts/arm-cell-counts.py [--check <cap> [--allow <arm's first file pattern>=<cap>]…] [<repo root>]   prints `<cells> <probes> <arm's first file pattern>`, largest
first; --check prints each arm over the cap, each `runs` regex that matches no cell and each probe that can't list its cells,
and exits 1 on any. --allow gives one arm its own cap (one that names no arm is a failure).
       scripts/arm-cell-counts.py --names <probe-file> <regex> [<repo root>]   prints the probe's cells the regex selects, one a line
(what the landing requires a PASS line of after a probe's `--only` run); exits 1 where the probe can't list or the regex names none.
The arms' `runs` calls are read as the shell reads them (quotes, `;`, `&&`, newlines): a quoted file name or regex counts, and
anything the counter can't resolve (a variable or substitution in an argument, more than two arguments, a file that isn't a
probe-*.js) fails closed, as does an arm that names a diagnostic or the nightly-only probe-look.js (a run of one passes nothing).
A probe's cells are what `node app/shell/list-cells.js <probe>` prints: the concrete name of every cell the probe would run, from
the probe's own code (its setup against stubs, each cell function returning its name instead of running its body: see that file
and app/shell/cell-list.js), so a loop, a helper or a ternary needs no reading here. A `runs` regex counts the names it matches;
a `runs <probe>` with no regex counts every cell of the probe; `probe "$f"` arms (the probe itself edited) are left out: the
landing runs an edited probe's added and edited cells, as many as the change has.
Fails closed: a probe that can't list (its setup fails, it makes cells in a loop over what only a running stack answers, it
never ends, the file is missing, `node` is not on the PATH) fails every arm that selects from it, naming the probe and why, with
or without --check. Never a guessed count. Guard: scripts/test-land-agent.sh § 5c (the cap)."""
import json, os, re, subprocess, sys
from concurrent.futures import ThreadPoolExecutor

args = sys.argv[1:]
cap = names_of = None
allow = {}
if args[:1] == ["--check"]: cap = int(args[1]); args = args[2:]
while cap is not None and args[:1] == ["--allow"]:
    head, n = args[1].rsplit("=", 1); allow[head] = int(n); args = args[2:]
if args[:1] == ["--names"]: names_of = args[1:3]; args = args[3:]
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

def statements(text):
    """The commands of a piece of shell as lists of (word, expands): words are unquoted as the shell does; a `;`, `&`, `|`,
    parenthesis or newline outside quotes ends a command; a word `expands` where an unquoted or double-quoted `$` or backtick, or an
    unquoted glob character, makes its value the shell's to find. An unterminated quote raises ValueError."""
    out, words, cur, dyn, i, n = [], [], None, False, 0, len(text)
    def end_word():
        nonlocal cur, dyn
        if cur is not None: words.append((cur, dyn))
        cur, dyn = None, False
    def end_stmt():
        nonlocal words
        end_word()
        if words: out.append(words)
        words = []
    while i < n:
        c = text[i]
        if c in " \t\r": end_word()
        elif c in ";&|()\n": end_stmt()
        elif c == "#" and cur is None:
            while i < n and text[i] != "\n": i += 1
            continue
        elif c == "\\":
            cur = (cur or "") + text[i + 1:i + 2]; i += 1
        elif c == "'":
            j = text.find("'", i + 1)
            if j < 0: raise ValueError("unterminated '")
            cur = (cur or "") + text[i + 1:j]; i = j
        elif c == '"':
            cur = cur or ""; i += 1
            while i < n and text[i] != '"':
                if text[i] == "\\" and text[i + 1:i + 2] in ('"', "\\", "$", "`"): i += 1
                elif text[i] in "$`": dyn = True
                cur += text[i]; i += 1
            if i >= n: raise ValueError('unterminated "')
        else:
            cur = (cur or "") + c
            if c in "$`*?[~": dyn = True
        i += 1
    end_stmt()
    return out

DIAGNOSTICS = {"probe.js", "probe-look.js"} | {f"probe-{x}.js" for x in ("dbg", "interact", "lag", "lag2", "parity", "polish", "preview", "round2")}
KEYWORDS = {"then", "do", "else", "elif", "if", "while", "!", "{"}

def runs_calls(head, rest):
    """([(probe, regex or None), …], [problem, …]) for the `runs` calls of one arm."""
    calls, problems = [], []
    try: stmts = statements(rest)
    except ValueError as e: return calls, [f"{head}: the arm's shell can't be read ({e}): no count is guessed"]
    for words in stmts:
        k = 0
        while k < len(words) and words[k][0] in KEYWORDS and not words[k][1]: k += 1
        if k >= len(words) or words[k] != ("runs", False): continue
        args = words[k + 1:]
        why = ("an argument is a variable, a substitution or a glob" if any(d for _, d in args)
               else "it takes a probe file and at most one regex" if not 1 <= len(args) <= 2
               else f"{args[0][0]} isn't a probe-*.js file" if not re.fullmatch(r"probe-[\w-]+\.js|probe\.js", args[0][0]) else None)
        if why:
            problems.append(f"{head}: `{' '.join(w for w, _ in words[k:])}` can't be read as a `runs` call ({why}): "
                            "write `runs <probe-*.js> ['<regex>']` with literal arguments")
        elif args[0][0] in DIAGNOSTICS:
            problems.append(f"{head}: {args[0][0]} is a diagnostic or probe-look.js: a run of it passes nothing, so no arm names it")
        else: calls.append((args[0][0], args[1][0] if len(args) == 2 else None))
    return calls, problems

bad = []

def arm_counts():
    table = []
    for head, rest in arms():
        calls, problems = runs_calls(head, rest)
        bad.extend(problems); table.append((head, calls))
    probes = sorted({p for _, calls in table for p, _ in calls})
    with ThreadPoolExecutor(max_workers=8) as ex: listed = dict(zip(probes, ex.map(list_cells, probes)))
    for head, calls in table:
        per = {}
        for probe, rx in calls:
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

if __name__ == "__main__" and names_of:
    probe, rx = (names_of + ["", ""])[:2]
    names, why = list_cells(probe)
    if names is None: print(f"{probe} can't list its cells ({why})", file=sys.stderr); sys.exit(1)
    got = [n for n in names if re.search(rx, n)]
    if not got: print(f"{probe} {rx!r} matches no cell", file=sys.stderr); sys.exit(1)
    print("\n".join(got))
elif __name__ == "__main__":
    rows = sorted(arm_counts(), key=lambda r: -r[0])
    if cap is None:
        for total, detail, head in rows: print(total, detail, head, sep="\t")
        if bad: print("\n".join(bad), file=sys.stderr); sys.exit(1)
    else:
        bad += [f"{head}: {total} cells of other probes ({detail}), more than {allow.get(head, cap)}" for total, detail, head in rows if total > allow.get(head, cap)]
        bad += [f"--allow {head}: no arm selecting other probes' cells starts with it" for head in allow if head not in {r[2] for r in rows}]
        print("\n".join(bad)); sys.exit(1 if bad else 0)
