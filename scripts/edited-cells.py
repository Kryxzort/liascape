#!/usr/bin/env python3
"""Which of the named cells of a UI probe a change adds or edits (names on stdin, the edited ones on stdout, one a line).

  python3 scripts/edited-cells.py <app/shell/probe-x.js> <base rev> < names      (from the repo's root)
  python3 scripts/edited-cells.py --patterns <probe> <base rev>       the edited cells as regexes (for --only), one a line

scripts/land-agent.sh asks: a cell the change wrote has to pass in the whole run, never only alone. Read by indentation
from the diff's lines on both sides. A cell's lines are the cell's; a helper's or a constant's are every cell's whose text
names it, or names a helper that does (transitively); a loop's or a wrapper's line is every cell's inside it; a state's (probe-matrix.js STATES) every cell's in that
state. Set-up no cell names (the page stub) edits no cell: what it breaks fails alone too, and so does the runner every cell
goes through (`const cell = async (name, fn) => { … }`, its lines and what only it names): a line in it is nothing. (A helper
of that name declared inside a cell is the cell's.) Comments and
blank lines are nothing.  Guard: scripts/test-land-agent.sh § 5e
"""
import re, subprocess, sys

patterns = sys.argv[1] == "--patterns"
path, base = sys.argv[1 + patterns], sys.argv[2 + patterns]
# no such file in the base: every cell is new
old = subprocess.run(["git", "show", f"{base}:{path}"], capture_output=True, text=True)
if old.returncode != 0: sys.stdout.write(".*\n" if patterns else sys.stdin.read()); sys.exit()
old, new = old.stdout.split("\n"), open(path, encoding="utf-8").read().split("\n")
diff = subprocess.run(["git", "diff", "-U0", base, "--", path], capture_output=True, text=True, check=True).stdout
word = "cell" if any(re.match(r"\s*const cell\b", ln) for ln in new + old) else "run"   # what this probe calls its runner
CELL = re.compile(rf"""(?<![\w.])(?:{word}|\w+Cell)\(\s*(?:(["'`])((?:\\.|(?!\1).)*)\1|[A-Za-z_]\w*\s*,)""")
CTL = re.compile(r"""^\s*(?:for \(.*\) \{?\s*|if \(.*\) )?C\[(?:(["'`])((?:\\.|(?!\1).)*)\1|\w+)\]\s*=""")
RUNNER = re.compile(r"\s*const (?:cell|run)\b")           # the probe's shared runner, scaffolding around every cell
DECL = re.compile(r"^\s*(?:async\s+)?(?:const|let|function\*?|class)\s+(\w+)")
LOOP = re.compile(r"^\s*(?:for|while|if|else|\}\s*else)\b")


def name_re(m):
    if m.group(1) is None: return ".*"                       # the name is a variable
    parts = re.split(r"\$\{[^}]*\}", m.group(2))             # a template's value can be anything
    return ".*".join(re.escape(re.sub(r"\\(.)", r"\1", p)) for p in parts)


def cells_on(line):
    """The cells a line opens. `const cell = async (name, fn) =>` defines the runner: no cell."""
    m = CTL.match(line)
    if m: return [".* × " + (".*" if m.group(1) is None else f".*{name_re(m)}.*")]   # `.*…`: inside a sequence too
    return [] if re.match(r"\s*const (cell|run)\b", line) else [name_re(c) for c in CELL.finditer(line)]


def closes(s): return s.lstrip()[:1] in ("}", ")", "]")
def indent(s): return len(s) - len(s.lstrip())


def chain(lines, i):
    """Line i (a closing line: its opener instead) and the openers it is nested in, innermost first."""
    if closes(lines[i]):
        i = next((j for j in range(i - 1, -1, -1) if lines[j].strip() and indent(lines[j]) == indent(lines[i])
                  and not closes(lines[j])), i)
    out, cur = [i], indent(lines[i])
    for j in range(i - 1, -1, -1):
        if cur == 0: break
        if lines[j].strip() and indent(lines[j]) < cur and not closes(lines[j]):
            out.append(j); cur = indent(lines[j])
    return out


def body(lines, i):
    """Line i and what is nested in it."""
    j = i + 1
    while j < len(lines) and (not lines[j].strip() or indent(lines[j]) > indent(lines[i])): j += 1
    return range(i, j)


def classify(lines, changed):
    cells = [(i, n) for i, ln in enumerate(lines) for n in cells_on(ln)]
    inside = lambda j: {n for i, n in cells if i in body(lines, j)}
    in_cells = {k for c, _ in cells for k in body(lines, c)}
    words = lambda j: set(re.findall(r"[A-Za-z_$][\w$]*", "\n".join(lines[k] for k in body(lines, j))))
    cell_words = [(n, words(c)) for c, n in cells]
    # who names whom, among the declarations outside the cells (a cell's own locals are no helpers)
    users = {}
    for j, ln in enumerate(lines):
        m = DECL.match(ln)
        if m and j not in in_cells and not RUNNER.match(ln):
            for w in words(j) - {m.group(1)}: users.setdefault(w, set()).add(m.group(1))
    closure = {}
    def named(name):  # it and every declaration naming it, transitively: a constant a helper reads, the helper a cell calls
        if name not in closure:
            seen, todo = {name}, [name]
            while todo:
                for u in users.get(todo.pop(), ()):
                    if u not in seen: seen.add(u); todo.append(u)
            closure[name] = seen
        return closure[name]
    for i in sorted(changed):
        if i >= len(lines): continue
        s = lines[i].strip()
        if not s or s.startswith(("//", "/*", "* ", "*/")): continue
        up = chain(lines, i)
        if any(RUNNER.match(lines[j]) and j not in in_cells for j in up): continue        # a line of the cell runner
        hit = next((c for c in (cells_on(lines[j]) for j in reversed(up)) if c), None)   # the outermost cell
        if hit: yield from hit; continue
        d = next((j for j in reversed(up) if DECL.match(lines[j])), None)                # the outermost declaration
        if d is not None:
            name = DECL.match(lines[d]).group(1)
            if name == "STATES":
                st = re.match(r"""\s*["']?(\w+)["']?:""", lines[up[-2]]) if len(up) > 1 else None
                yield f"{st.group(1)} × .*" if st else ".*"
                continue
            yield from inside(d)
            ns = named(name)
            yield from (n for n, w in cell_words if w & ns)
        for j in up:
            if LOOP.match(lines[j]): yield from inside(j)


add, rem = set(), set()
for oa, on, na, nn in re.findall(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", diff, re.M):
    rem |= set(range(int(oa) - 1, int(oa) - 1 + int(on or 1)))
    add |= set(range(int(na) - 1, int(na) - 1 + int(nn or 1)))
out = set(classify(new, add)) | set(classify(old, rem))
if patterns: print("\n".join(sorted(out)), end="\n" if out else ""); sys.exit()
for name in sys.stdin.read().split("\n"):
    if name and any(re.fullmatch(p, name) for p in out): print(name)
