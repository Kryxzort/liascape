#!/usr/bin/env bash
# Writes a release's section of CHANGELOG.md (Keep a Changelog) from the `Changelog:` trailers of the commits since the
# last version tag (scripts/git-hooks/commit-msg checks them; `git log <last tag>..HEAD --format='%(trailers:key=Changelog,
# valueonly)'` shows them). A section already there keeps what it says and gets only the entries it lacks, so a
# hand-written one is added to and a second run changes nothing; after rewording an entry by hand, don't run it again.
# A commit and its revert, both since the last tag, cancel out, and an entry already written for it goes. Commits with no trailer are named on stderr: read them
# and add what a user would notice. The first release (no earlier v* tag) lists only Added lines: no one used the
# build before it, so its Changed, Fixed and Removed lines (fixes to things no user had) are left out, counted on stderr, and
# dropped from a section an earlier run wrote; later versions keep every kind (docs/decisions.md § List Only Added In A
# First Release's Changelog). It commits, tags and publishes nothing.
#
# Usage: bash scripts/changelog.sh <x.y.z> [--date YYYY-MM-DD] [--from <commit>] [--print]
#   --date   the section's date (today)        --from  start after this commit, not the last v* tag (with no tag yet:
#   --print  print the section, write nothing          after the commit that added CHANGELOG.md)
# Guard: scripts/test-changelog.sh
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
exec python3 -I - "$@" <<'PY'
import argparse, datetime, os, re, subprocess, sys
KINDS = ["Added", "Changed", "Fixed", "Removed"]
URL = "https://github.com/Kryxzort/liascape"
HEAD = "# Changelog\n\nWhat changed for someone using Liascape.\n"
def die(msg): sys.exit(f"changelog: {msg}")
def git(*a):
    p = subprocess.run(["git", *a], capture_output=True, text=True)
    return p.stdout.strip() if p.returncode == 0 else ""

ap = argparse.ArgumentParser(prog="changelog.sh")
ap.add_argument("version"); ap.add_argument("--date", default=datetime.date.today().isoformat())
ap.add_argument("--from", dest="base"); ap.add_argument("--print", dest="show", action="store_true")
o = ap.parse_args()
if not re.fullmatch(r"\d+\.\d+\.\d+", o.version): die(f"the version is x.y.z, not {o.version!r}")
if git("tag", "--list", f"v{o.version}"): die(f"v{o.version} is already tagged")
last = git("describe", "--tags", "--abbrev=0", "--match", "v[0-9]*")
base = o.base or last or git("log", "--diff-filter=A", "--format=%H", "-1", "--", "CHANGELOG.md")
if not base: die("no v* tag and no CHANGELOG.md in the history: say where to start with --from <commit>")
if not git("rev-parse", "--verify", "--quiet", f"{base}^{{commit}}"): die(f"no such commit: {base}")

# newest first, so a revert is seen before what it reverts (and a reverted revert takes nothing back)
log = subprocess.run(["git", "log", "--topo-order", "--no-merges", f"{base}..HEAD", "--format=%H%x1f%s%x1f%b%x1f%(trailers:key=Changelog,valueonly,unfold)%x1e"],
                     capture_output=True, text=True, check=True).stdout
commits = [c.strip("\n").split("\x1f") for c in log.split("\x1e") if c.strip()]
here = {c[0] for c in commits}
undone, kept, off, bare = set(), [], [], []
for sha, title, body, trailers in commits:
    reverts = re.findall(r"^This reverts commit ([0-9a-f]{40})", body, re.M)
    lines = [t for t in (l.strip() for l in trailers.splitlines()) if t]
    if sha in undone: off.append(lines); continue
    undone.update(reverts)
    # a revert of nothing but commits of this release changes nothing for a user, whatever its own trailer says
    if reverts and set(reverts) <= here: off.append(lines); continue
    if not lines: bare.append(f"{sha[:8]} {title}")
    kept.append(lines)
def by_kind(commits):
    out = {k: [] for k in KINDS}
    for lines in reversed(commits):  # oldest first: what came first reads first
        for t in lines:
            kind, _, text = t.partition(": ")
            if kind in out and text.strip() and text.strip() not in out[kind]: out[kind].append(text.strip())
    return out
new, gone = by_kind(kept), by_kind(off)
first = not last
if first:
    left = sum(len(new[k]) for k in KINDS[1:])
    for k in KINDS[1:]: new[k], gone[k] = [], []
    if left: print(f"changelog: first release, so {left} Changed, Fixed or Removed line(s) are left out; it lists only Added", file=sys.stderr)

doc = open("CHANGELOG.md").read() if os.path.exists("CHANGELOG.md") else HEAD
m = re.search(rf"^## \[{re.escape(o.version)}\].*?(?=^## \[|^\[[^\]]+\]: |\Z)", doc, re.M | re.S)
def entries(section):
    """The section as [(heading or "", [entry, ...])]; an entry keeps its wrapped lines, loose text is its own entry."""
    out, text = [("", [])], section.split("\n", 1)[1] if "\n" in section else ""
    for block in re.split(r"^(?=### )", text, flags=re.M):
        head = ""
        if block.startswith("### "): head, _, block = block.partition("\n"); head = head[4:].strip()
        items = [i.strip("\n") for i in re.split(r"^(?=- )", block, flags=re.M) if i.strip()]
        if head: out.append((head, items))
        else: out[0][1].extend(items)
    return out
had = entries(m.group(0)) if m else [("", [])]
if first: had = [(h, items) for h, items in had if h not in KINDS[1:]]
flat = lambda i: " ".join(i.split())
for k in KINDS:
    # an entry an earlier run wrote, whose commit was reverted since
    stale = {flat(f"- {t}") for t in gone[k] if t not in new[k]}
    had = [(h, [i for i in items if flat(i) not in stale] if h == k else items) for h, items in had]
    had = [(h, items) for h, items in had if items or h != k]
    known = [flat(i) for h, items in had if h == k for i in items]
    add = [f"- {t}" for t in new[k] if flat(f"- {t}") not in known]
    if not add: continue
    at = next((i for i, (h, _) in enumerate(had) if h == k), None)
    if at is None:
        # in Keep a Changelog's order: before the first later kind
        later = [i for i, (h, _) in enumerate(had) if h in KINDS[KINDS.index(k) + 1:]]
        had.insert(later[0] if later else len(had), (k, add))
    else: had[at][1].extend(add)
dated = m and re.search(r"\] - (\d{4}-\d\d-\d\d)", m.group(0).split("\n")[0])
parts = [f"## [{o.version}] - {dated.group(1) if dated else o.date}"]
for h, items in had:
    if h: parts.append(f"### {h}")
    # the bullets of a list stay together; any other text stands on its own
    if items: parts.append("\n".join(items) if h else "\n\n".join(items))
section = "\n\n".join(parts) + "\n\n"
if bare:
    print(f"changelog: {len(bare)} commit(s) with no Changelog trailer since {base[:12]}:", *(f"  {b}" for b in bare), sep="\n", file=sys.stderr)
if o.show:
    print(section, end=""); sys.exit(0)
if m: doc = doc[:m.start()] + section + doc[m.end():]
else:
    at = re.search(r"^## \[|^\[[^\]]+\]: ", doc, re.M)
    doc = doc[:at.start()] + section + doc[at.start():] if at else doc.rstrip("\n") + "\n\n" + section
link = f"[{o.version}]: " + (f"{URL}/compare/{last}...v{o.version}" if last else f"{URL}/releases/tag/v{o.version}")
if not re.search(rf"^\[{re.escape(o.version)}\]: ", doc, re.M):
    at = re.search(r"^\[[^\]]+\]: ", doc, re.M)
    doc = doc[:at.start()] + link + "\n" + doc[at.start():] if at else doc.rstrip("\n") + "\n\n" + link + "\n"
with open("CHANGELOG.md.tmp", "w") as f: f.write(doc.rstrip("\n") + "\n")
os.replace("CHANGELOG.md.tmp", "CHANGELOG.md")
print(f"changelog: CHANGELOG.md § {o.version}, {sum(map(len, new.values()))} entr{'y' if sum(map(len, new.values())) == 1 else 'ies'} since {base[:12]}")
PY
