#!/usr/bin/env python3
"""A GitHub PR's CodeRabbit review as scripts/land-agent.sh's review of an agent's branch (its --pr-review <N>).

    python3 -I scripts/land-agent-pr-review.py <worktree> <branch> <PR number> <out.jsonl> [<head>]

The local CLI allows 3 reviews per repo per rolling hour; a branch that hits the limit goes up as a PR and CodeRabbit
reviews it there. That review counts only when it is complete and of this very change, so it is judged like a local one:
  - fresh: the PR's head is <head> (land-agent's: the worktree's HEAD after its rebase; default the worktree's HEAD), or
    the PR's diff (GitHub's) is the same change as <head>'s diff against <branch>, every byte of it, whitespace too
    (scripts/land-agent-diff-id.py; not `git patch-id`, which drops whitespace even inside a string literal); else
    stale, saying which;
  - complete: CodeRabbit's summary comment (`auto-generated comment: summarize by coderabbit.ai`) exists, holds its
    walkthrough (`walkthrough_start`) and names the PR's head (`change_assessment_commit:"<sha>"` or
    `"sourceCommitId":"<sha>"`), and carries no block saying the review is in progress, skipped, rate limited or paused
    (its `auto-generated comment: <kind> by coderabbit.ai` markers, and the words "Review skipped", "Review limit reached",
    "Currently processing", outside its walkthrough and other `<x>_start` … `<x>_end` prose); a CodeRabbit review object
    exists for the head commit, with its review-status record (`auto-generated comment by CodeRabbit for review status`)
    and every batch of its publication (`coderabbit-review-publication v1 … batch=<i>/<n>`: a review without that record,
    or one this script can't read, is refused, since only it says the review is all posted); and it covers all the
    landing brings: its "between <from> and <head>" starts at a commit <branch> holds (with the PR's diff proven equal,
    also at the PR's base), never at an earlier push or at the base of a PR stacked on another agent commit, the heads
    matching or not (ask `@coderabbitai full review` on a PR based on <branch>);
  - its findings: CodeRabbit's inline comments of that review (not replies in a thread) and the findings in the review's
    own body (each closed by `<!-- cr-comment:v1:… -->`); fewer inline comments than the body's `actionable-inline:`
    markers (or the sum over its batches of "Actionable comments posted: N", which counts the inline comments of its own
    batch only) is a review not fully read, refused.
The PR's head and the worktree's are read again last: a push to the PR, or a commit in the worktree, while the answers
were read refuses (the review would stand for a commit it never saw).
Saved in land-agent's local-review format (`{"type":"finding",…}` lines, then `{"type":"complete",…,"findings":N}`), with
the PR number in each record, so `--reviewed` judges it the same way. Nothing is saved on a refusal.
Exit: 0 no findings, 4 findings (both saved); 6 refused (the reason on stderr); 1 usage.
Guard: scripts/test-land-agent.sh § 7c
"""
import json, os, re, subprocess, sys

if len(sys.argv) not in (5, 6) or not sys.argv[3].isdigit():
    print(__doc__.split("\n\n")[1], file=sys.stderr); sys.exit(1)
wt, branch, pr, out = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4]
BOTS = {"coderabbitai[bot]", "coderabbitai"}
BAD_KIND = re.compile(r"(?i)progress|skip|rate.?limit|paused|review failed|error")
BAD_TEXT = re.compile(r"(?i)review skipped|review limit reached|currently processing|reviews? paused")


def refuse(msg):
    print(f"PR #{pr}: {msg}", file=sys.stderr); sys.exit(6)


def run(cmd, what, stdin=None, raw=False):  # raw: bytes in and out (a diff's CRs and every other byte kept)
    try:
        p = subprocess.run(cmd, cwd=wt, input=stdin, capture_output=True, text=not raw, timeout=180)
    except FileNotFoundError:
        refuse(f"no {cmd[0]} on PATH ({what})")
    except subprocess.TimeoutExpired:
        refuse(f"{cmd[0]} didn't answer in 180 s ({what})")
    return p


def gh(*args, raw=False):
    p = run(["gh", *args], f"reading {args[-1]}", raw=raw)
    if p.returncode != 0:
        stderr = p.stderr.decode(errors="replace") if raw else p.stderr
        err = [ln for ln in stderr.splitlines() if ln.strip() and not ln.startswith(("hint:", "  "))]
        refuse(f"gh failed (exit {p.returncode}) reading {args[-1]}: {err[-1] if err else '(no message)'}")
    return p.stdout


def ghjson(path, paginate=False):
    raw = gh("api", *(["--paginate"] if paginate else []), path).strip()
    # --paginate prints one JSON value per page, back to back
    dec, i, vals = json.JSONDecoder(), 0, []
    try:
        while i < len(raw):
            v, i = dec.raw_decode(raw, i)
            vals.append(v)
            while i < len(raw) and raw[i].isspace(): i += 1
    except ValueError:
        refuse(f"gh's answer for {path} isn't JSON")
    if not paginate:
        return vals[0] if vals else {}
    return [x for v in vals for x in (v if isinstance(v, list) else [v])]


def git(*args, stdin=None):
    return run(["git", *args], "git", stdin)


DIFF_ID = os.path.join(os.path.dirname(os.path.abspath(__file__)), "land-agent-diff-id.py")


def diff_id(*args, stdin=b""):  # the change's identity, byte for byte: scripts/land-agent-diff-id.py
    p = run([sys.executable, "-I", DIFF_ID, *args], "the diff's identity", stdin, raw=True)
    if p.returncode != 0:
        refuse(f"couldn't take the identity of a diff: {p.stderr.decode(errors='replace').strip() or '(no message)'}")
    return p.stdout.decode().strip()


def text(html):  # a comment's words, without its HTML, its hidden markers and its fix-it prompt for agents
    s = re.sub(r"(?s)<!-- ai-agent-prompt:start -->.*?<!-- ai-agent-prompt:end -->", "", html)
    s = re.sub(r"(?s)<!--.*?-->|<[^>]+>", "", s)
    return re.sub(r"\n{3,}", "\n\n", s).strip()


SEV = r"(Critical|Major|Minor|Trivial|Nitpick|Info)"


def severity(html):  # a badge's alt text, else the bold word an inline comment opens with
    m = re.search(rf'alt="{SEV}"', html) or re.search(rf"\*\*\s*{SEV}\s*\*\*", text(html)[:300])
    return m.group(1).lower() if m else "unknown"


repo = "repos/{owner}/{repo}"
pull = ghjson(f"{repo}/pulls/{pr}")
prhead, prbase = (pull.get("head") or {}).get("sha", ""), (pull.get("base") or {}).get("sha", "")
if not re.fullmatch(r"[0-9a-f]{40}", prhead):
    refuse("gh gave no head commit for it")
want = sys.argv[5] if len(sys.argv) == 6 else "HEAD"
head = git("rev-parse", "--verify", "-q", want + "^{commit}").stdout.strip()
if not head:
    refuse(f"{want} isn't a commit in {wt}")
mb = git("merge-base", head, branch).stdout.strip()
mine = diff_id(wt, mb, head)

# ---- fresh: the head, else the same diff ----
if prhead == head:
    fresh = f"its head is this branch's head {head[:8]}"
else:
    theirs = diff_id("-", stdin=gh("api", "-H", "Accept: application/vnd.github.v3.diff", f"{repo}/pulls/{pr}", raw=True))
    if not mine or theirs != mine:
        refuse(f"stale: its head {prhead[:8]} isn't this branch's head {head[:8]} (after the rebase onto {branch}), and its diff "
               f"(id {theirs[:12] or 'none'}) isn't the branch's diff against {branch} (id {mine[:12] or 'none'}): "
               f"push the branch to the PR and wait for CodeRabbit's review of it, or review it locally")
    fresh = f"its head {prhead[:8]} isn't this branch's {head[:8]}, but its diff equals the rebased branch's (id {mine[:12]})"

# ---- the summary comment: there, finished, of the head ----
comments = [c for c in ghjson(f"{repo}/issues/{pr}/comments", True) if (c.get("user") or {}).get("login") in BOTS]
summaries = sorted((c for c in comments if "auto-generated comment: summarize by coderabbit.ai" in (c.get("body") or "")),
                   key=lambda c: c.get("updated_at") or c.get("created_at") or "")
if not summaries:
    refuse("no CodeRabbit summary / walkthrough comment on it (the review hasn't run, or is still running)")
summary = summaries[-1]["body"]
# its status blocks only: the walkthrough and the other `<x>_start` … `<x>_end` sections are CodeRabbit's prose about the
# change, and a change to this very flow names a refusal's words there
status = re.sub(r"(?s)<!-- (\w+)_start -->.*?<!-- \1_end -->", "", summary)
for kind in re.findall(r"auto-generated comment: ([^>]*?) by coderabbit\.ai", status):
    if BAD_KIND.search(kind):
        state = next((w for k, w in (("progress", "still in progress"), ("skip", "skipped"), ("rate", "rate limited"),
                                     ("pause", "paused")) if k in kind.lower()), "failed")
        refuse(f"CodeRabbit's review is {state} (its summary's '{kind}' block): wait for a complete review of {prhead[:8]}")
bad = BAD_TEXT.search(status)
if bad:
    refuse(f"CodeRabbit's summary says {bad.group(0)!r}: wait for a complete review of {prhead[:8]}")

# ---- the review object of the head, all of it posted ----
reviews = [r for r in ghjson(f"{repo}/pulls/{pr}/reviews", True) if (r.get("user") or {}).get("login") in BOTS]
mine_reviews = [r for r in reviews if r.get("commit_id") == prhead and r.get("state") != "PENDING"]
if not mine_reviews:
    last = sorted(reviews, key=lambda r: r.get("submitted_at") or "")
    refuse(f"no CodeRabbit review of its head {prhead[:8]}"
           + (f" (the latest is of {last[-1].get('commit_id', '?')[:8]})" if last else " (none at all yet)")
           + ": wait for it, or ask `@coderabbitai review` on the PR")
if "walkthrough_start" not in summary:
    refuse("CodeRabbit's summary comment has no walkthrough yet (still running)")
if f'change_assessment_commit:"{prhead}"' not in summary and f'"sourceCommitId":"{prhead}"' not in summary:
    refuse(f"CodeRabbit's summary isn't of its head {prhead[:8]} (it was written for an earlier push): wait for it to catch up")
PUB = re.compile(r"coderabbit-review-publication v1 publication=(\S+) attempt=\S+ batch=(\d+)/(\d+)")
groups = {}
for r in mine_reviews:
    m = PUB.search(r.get("body") or "")
    # no record (or one in a shape not read here) proves nothing about the batches, and a guess of 1/1 could pass a
    # review whose findings are still being posted. Guard: scripts/test-land-agent.sh § 7c nopub
    if not m or not 1 <= int(m.group(2)) <= int(m.group(3)):
        refuse(f"CodeRabbit's review {r.get('id')} of {prhead[:8]} carries no publication record this script reads "
               f"(`coderabbit-review-publication v1 publication=… attempt=… batch=<i>/<n>`): can't tell it is all posted")
    key, b, n = m.group(1), int(m.group(2)), int(m.group(3))
    groups.setdefault(key, {"n": n, "batches": set(), "reviews": []})
    g = groups[key]; g["batches"].add(b); g["reviews"].append(r); g["n"] = max(g["n"], n)
STATUS = "auto-generated comment by CodeRabbit for review status"
done = [g for g in groups.values() if g["batches"] >= set(range(1, g["n"] + 1))
        and any(STATUS in (r.get("body") or "") for r in g["reviews"])]
if not done:
    g = max(groups.values(), key=lambda g: max(r.get("submitted_at") or "" for r in g["reviews"]))
    have = ", ".join(f"batch={b}/{g['n']}" for b in sorted(g["batches"]))
    refuse(f"CodeRabbit's review of {prhead[:8]} is only partly posted ({have}"
           + ("" if any(STATUS in (r.get("body") or "") for r in g["reviews"]) else ", no review-status record")
           + "): wait for the rest")
g = max(done, key=lambda g: max(r.get("submitted_at") or "" for r in g["reviews"]))
rv = sorted(g["reviews"], key=lambda r: r.get("submitted_at") or "")
bodies = "\n".join(r.get("body") or "" for r in rv)

# ---- the whole PR, not the last push only ----
rng = re.search(r"between ([0-9a-f]{7,40}) and ([0-9a-f]{7,40})", bodies)
if not rng:
    refuse(f"CodeRabbit's review of {prhead[:8]} says no commit range (\"between <from> and <to>\"): can't tell it covers the whole PR")
frm, to = rng.groups()
if not prhead.startswith(to):
    refuse(f"CodeRabbit's review covers up to {to[:8]}, not the head {prhead[:8]}")
# The landing brings every commit of HEAD that <branch> lacks; a range from a commit <branch> holds covers them all. A
# matching head proves nothing about the range: a PR stacked on a branch with the agent's first commit has the same head
# and a review that never saw that commit. The PR's base stands in only when its diff was proven equal to the landing's.
# Guard: scripts/test-land-agent.sh § 7c (incremental, stacked)
held = (git("cat-file", "-e", f"{frm}^{{commit}}").returncode == 0
        and git("merge-base", "--is-ancestor", frm, branch).returncode == 0)
if not (held or (prhead != head and prbase.startswith(frm))):
    refuse(f"CodeRabbit's review covers only {frm[:8]}..{to[:8]}, not all this landing brings (its changes since {mb[:8]} on "
           f"{branch}): a review of a later push, or of a PR stacked on another branch. Ask `@coderabbitai full review` on a PR "
           f"based on {branch} and run this again once it is posted")

# ---- the findings ----
ids = {r.get("id") for r in rv}
inline = [c for c in ghjson(f"{repo}/pulls/{pr}/comments", True)
          if (c.get("user") or {}).get("login") in BOTS and c.get("pull_request_review_id") in ids and not c.get("in_reply_to_id")]
named = len(set(re.findall(r"actionable-inline:([0-9a-f]+)", bodies)))
# "Actionable comments posted: N" sits in each batch's own review and counts that batch's inline comments (on this
# repo's PRs each count matches the inline comments of its own review object; none yet had two batches): a publication
# of several batches posts their sum. A batch posted twice counts once. Guard: scripts/test-land-agent.sh § 7c twobatch
per_batch = {}
for r in rv:
    b = int(PUB.search(r.get("body") or "").group(2))
    for n in re.findall(r"Actionable comments posted: (\d+)", r.get("body") or ""):
        per_batch[b] = max(per_batch.get(b, 0), int(n))
posted = sum(per_batch.values())
found = []
for c in inline:
    found.append({"type": "finding", "source": "github_pr", "pr": pr, "severity": severity(c.get("body") or ""),
                  "file": c.get("path"), "line": c.get("line") or c.get("original_line"), "comment": text(c.get("body") or ""),
                  "url": c.get("html_url")})
for r in rv:
    b = r.get("body") or ""
    start = 0
    for m in re.finditer(r"<!-- (?:actionable-findings-layout:v1|actionable-inline:[0-9a-f]+) -->", b):
        start = m.end()
    for m in re.finditer(r"<!-- cr-comment:v1:([0-9a-f]+) -->", b):
        chunk = b[start:m.start()]; start = m.end()
        f = re.search(r"<code>([^<]+)</code>, lines? <code>", chunk) or re.search(r"<code>([^<]+)</code>", chunk); ln = re.search(r"lines? <code>(\d+)", chunk)
        found.append({"type": "finding", "source": "github_pr", "pr": pr, "severity": severity(chunk),
                      "file": f.group(1) if f else None, "line": int(ln.group(1)) if ln else None, "comment": text(chunk),
                      "url": r.get("html_url"), "id": m.group(1)})
# both counts name inline comments: the body's own findings never make up for a missing one. Guard: § 7c posted
if len(inline) < max(named, posted):
    refuse(f"CodeRabbit's review of {prhead[:8]} names {max(named, posted)} inline actionable comment(s), but only {len(inline)} "
           f"were read: run again")

# every answer above is judged against the head read first: a push to the PR since then may have given the diff, the
# summary or the comments of another commit, so the head is read again last
now = (ghjson(f"{repo}/pulls/{pr}").get("head") or {}).get("sha", "")
if now != prhead:
    refuse(f"its head moved from {prhead[:8]} to {now[:8] or '(none)'} while it was read: run again once CodeRabbit has reviewed the new head")
# and so is the worktree's: a commit made there meanwhile is one this review never saw, and land.sh would land it.
# Guard: scripts/test-land-agent.sh § 7c (a commit in the worktree while the review is read)
wnow = git("rev-parse", "HEAD").stdout.strip()
if wnow != head:
    refuse(f"the worktree moved from {head[:8]} to {wnow[:8] or '(none)'} while the review was read: that commit was never "
           f"reviewed — run again once the worktree holds what is to land")

url = pull.get("html_url") or ""
rec = [{"type": "review_context", "source": "github_pr", "pr": pr, "url": url, "commit": prhead, "local_head": head, "fresh": fresh,
        "reviews": sorted(ids), "range": f"{frm}..{to}"}] + found
rec.append({"type": "complete", "status": "review_completed", "findings": len(found), "source": "github_pr", "pr": pr,
            "commit": prhead})
tmp = out + ".tmp"
with open(tmp, "w", encoding="utf-8") as fh:
    fh.write("".join(json.dumps(x, ensure_ascii=False, separators=(",", ":")) + "\n" for x in rec))
os.replace(tmp, out)
print(f"PR #{pr}{' ' + url if url else ''}: CodeRabbit's review of {prhead[:8]} ({fresh}): {len(found)} finding(s)")
sys.exit(4 if found else 0)
