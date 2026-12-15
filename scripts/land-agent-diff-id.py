#!/usr/bin/env python3
"""The identity of a change for scripts/land-agent.sh: its saved review's key and --pr-review's "same diff" test.

    python3 -I scripts/land-agent-diff-id.py <worktree> <from> <to>   # `git diff <from> <to>`, with fixed options
    python3 -I scripts/land-agent-diff-id.py -                         # a diff on stdin (GitHub's diff of a PR)

Prints a 40-hex id, or nothing for an empty diff. Every byte a change adds, removes or keeps as context counts,
whitespace included: `git patch-id --stable` drops all whitespace, so `"a b"` and `"ab"` in a string literal, or a
changed indentation, would pass for the reviewed change. Only what a rebase onto a moved base changes without changing
the change is left out: the `index <blob>..<blob>` lines, the hunk headers' line numbers (and the function name after
them), and the order of the files. The git side pins every option that shapes the text (prefixes, context, renames,
algorithm, no colour, no external diff or textconv), so a user's git config can't make the same change read differently.
Exit: 0, or 1 on usage or a git failure.
Guard: scripts/test-land-agent.sh § 7c (whitespace, rebase)
"""
import hashlib, re, subprocess, sys

GIT = ["git", "-c", "core.quotePath=true", "-c", "diff.noprefix=false", "-c", "diff.mnemonicPrefix=false",
       "-c", "diff.suppressBlankEmpty=false", "-c", "diff.relative=false",
       "diff", "--no-color", "--no-ext-diff", "--no-textconv", "-M", "-U3", "--diff-algorithm=myers", "--indent-heuristic",
       "--src-prefix=a/", "--dst-prefix=b/"]
HUNK = re.compile(rb"^@@ -\d+(?:,\d+)? \+\d+(?:,\d+)? @@")


def ident(diff: bytes) -> str:
    files, lines, hunk = [], None, False
    for ln in diff.split(b"\n"):
        if ln.startswith(b"diff --git "):
            lines, hunk = [ln], False; files.append(lines); continue
        if lines is None:
            continue   # anything before the first file (GitHub sends nothing there)
        if HUNK.match(ln):
            hunk = True; lines.append(b"@@"); continue
        if not hunk and ln.startswith(b"index "):
            continue
        lines.append(ln)
    # a file's text ends at its last line, whatever separates it from the next file's
    ids = sorted(hashlib.sha1(b"\n".join(f).rstrip(b"\n")).hexdigest() for f in files)
    return hashlib.sha1("\n".join(ids).encode()).hexdigest() if ids else ""


if sys.argv[1:] == ["-"]:
    data = sys.stdin.buffer.read()
elif len(sys.argv) == 4:
    p = subprocess.run(GIT + [sys.argv[2], sys.argv[3], "--"], cwd=sys.argv[1], capture_output=True)
    if p.returncode != 0:
        sys.stderr.write(p.stderr.decode(errors="replace")); sys.exit(1)
    data = p.stdout
else:
    print(__doc__.split("\n\n")[1], file=sys.stderr); sys.exit(1)
out = ident(data)
if out:
    print(out)
