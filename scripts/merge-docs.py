#!/usr/bin/env python3
"""Git merge driver for docs/TODO.md and docs/decisions.md (`.gitattributes`; set up once per clone with
`bash scripts/setup-clone.sh`).

Both files are lists of blocks: a heading (`## …`, `### …`) or a list item (`12. [ ] …`, `- [ ] …`) with its
continuation lines. Two branches nearly always touch different blocks (one adds an item, the other deletes the one it
built), yet git's line merge conflicts as soon as their hunks are neighbours. This merges block by block instead:

- the result keeps the current side's (%A) blocks and order;
- a block the other side (%B) added goes where it was added there: after the base block it follows (the last one it
  replaced, when it took a deleted block's place) or a block both sides added (a new heading), after this side's own
  additions at that spot;
- a block the other side deleted or changed is deleted or changed here too, unless this side changed it as well;
- a block both sides changed, or both added, differently gets conflict markers (exit 1, git stops as usual);
- an added numbered item whose number this side already uses takes the next free number of its section.

A block is identified by its first line without the item number, and compared without that number, so a renumbering
on either side is no change. Its trailing blank lines are not part of it: they are the gap before the next block, so a
neighbour added or deleted next to it is no change to it either; gaps merge three-way like blocks.
Usage (git fills it in): merge-docs.py %O %A %B — writes the result to %A.
"""
import difflib
import re
import sys

START = re.compile(r"^(#{2,3} |\d+\. \[[ x]\] |- \[[ x]\] )")
NUM = re.compile(r"^(\d+)\. ")


def blocks(text):
    lines = text.splitlines(keepends=True)
    out, cur = [], []
    for ln in lines:
        if START.match(ln) and cur:
            out.append("".join(cur))
            cur = []
        cur.append(ln)
    if cur:
        out.append("".join(cur))
    return out


def key(block):
    first = block.split("\n", 1)[0]
    return NUM.sub("", first).strip()


def keyed(bs):
    seen, out = {}, []
    for b in bs:
        k = key(b)
        seen[k] = seen.get(k, 0) + 1
        out.append(((k, seen[k]), b))
    return out


def split_gap(block):
    """A block's text without its trailing blank lines, and those blank lines."""
    lines = block.splitlines(keepends=True)
    i = len(lines)
    while i > 1 and not lines[i - 1].strip():
        i -= 1
    return "".join(lines[:i]), "".join(lines[i:])


def parse(text):
    """[(key, body, gap)] in file order."""
    return [(k, *split_gap(b)) for k, b in keyed(blocks(text))]


def match_edits(O, X):
    """Give a block that one side edited (its first line too) the key of the base block it came from: the most similar
    base block that side no longer has, when similar enough."""
    have = {k for k, _, _ in X}
    gone = [k for k in O if k not in have]
    out = []
    for k, b, g in X:
        if k not in O and gone:
            best = max(gone, key=lambda c: difflib.SequenceMatcher(None, O[c], b).ratio())
            if difflib.SequenceMatcher(None, O[best], b).ratio() >= 0.6:
                gone.remove(best)
                k = best
        out.append((k, b, g))
    return out


def renumber_added(final, added, adopted):
    """An added numbered item whose number its section already uses (on this side) takes the section's next free one.
    An item that took the other side's renumbering goes back to this side's number (adopted: key -> this side's text)
    when the new one is taken, so a renumbering never makes two items share a number."""
    out, sec = [], []
    num = lambda b: int(NUM.match(b).group(1)) if NUM.match(b) else None
    def flush():
        used = {num(b) for k, b in sec if num(b) is not None and k not in added and k not in adopted}
        texts = [b for _, b in sec]
        # A renumbering whose new number is taken goes back to this side's number, which can take another adopted item's
        # new number in turn: repeat until none clashes. This side's own numbers never clash with each other.
        took = [i for i, (k, b) in enumerate(sec) if k in adopted and num(b) is not None]
        back = set()
        while True:
            for i in back:
                texts[i] = with_number(sec[i][1], adopted[sec[i][0]])
            taken = used | {num(texts[i]) for i in back}
            clash = [i for i in took if i not in back and num(texts[i]) in taken]
            if not clash:
                break
            back.update(clash)
        used |= {num(texts[i]) for i in took}
        top = max(used, default=0)
        for i, (k, b) in enumerate(sec):
            n = num(b)
            if k in added and n is not None:
                if n in used:
                    top += 1
                    n = top
                    texts[i] = NUM.sub(f"{n}. ", b, count=1)
                used.add(n)
                top = max(top, n)
        out.extend(texts)
        sec.clear()
    for k, b in final:
        if b.startswith("## "):
            flush()
            out.append(b)
            continue
        sec.append((k, b))
    flush()
    return out


def same(x, y):
    """Equal but for the item number and a final newline: a renumbering, or a block that became or stopped being the
    file's last, is no edit."""
    norm = lambda t: NUM.sub("", t, count=1).rstrip("\n")
    return norm(x) == norm(y)


def with_number(text, src):
    """text with src's item number, so taking the other side's edit keeps this side's renumbering."""
    m = NUM.match(src)
    return NUM.sub(f"{m.group(1)}. ", text, count=1) if m and NUM.match(text) else text


def markers(a, b):
    nl = lambda t: t if t.endswith("\n") else t + "\n"
    return f"<<<<<<< ours\n{nl(a)}=======\n{nl(b)}>>>>>>> theirs\n"


def with_context(side):
    """Each block of a side with the key that follows it there and the gap that precedes it there."""
    return [(k, b, g, side[i + 1][0] if i + 1 < len(side) else None, side[i - 1][2] if i else None)
            for i, (k, b, g) in enumerate(side)]


def merge(o_text, a_text, b_text):
    o = parse(o_text)
    O = {k: b for k, b, _ in o}
    A, B = match_edits(O, parse(a_text)), match_edits(O, parse(b_text))
    Ad, Bd = {k: b for k, b, _ in A}, {k: b for k, b, _ in B}
    conflict = False
    # This side's blocks in its order, None where the block goes (the other side deleted it).
    kept, adopted = [], {}
    for k, a, g, nxt, pg in with_context(A):
        t = a
        if k in O and k not in Bd:  # the other side deleted it
            t = None if same(a, O[k]) else a  # this side changed what the other deleted: keep this side's
        elif k in O and not same(Bd[k], O[k]):  # the other side changed it
            if same(a, O[k]) or same(a, Bd[k]):
                t = with_number(Bd[k], a)
            else:
                conflict, t = True, markers(a, Bd[k])
        elif k not in O and k in Bd and not same(a, Bd[k]):  # both added it, differently
            conflict, t = True, markers(a, Bd[k])
        if t is not None and k in O and k in Bd and not t.startswith("<<<<<<<"):
            num = lambda x: (NUM.match(x) or (None, None))[1]
            if num(a) == num(O[k]) != num(Bd[k]):  # the number merges like the text: the other side renumbered it
                t, adopted[k] = with_number(t, Bd[k]), a
        kept.append((k, t, g, nxt, pg))
    # Blocks the other side added, each with the block it follows there: the last block both sides added before it in
    # the same run (a heading both added), else the base block before the run (for a block that took deleted ones'
    # place, the last of those: it sits where they were, after whatever this side added next to them).
    okeys, bkeys = [k for k, _, _ in o], [k for k, _, _ in B]
    bctx = with_context(B)
    added = []
    for tag, i1, i2, j1, j2 in difflib.SequenceMatcher(None, okeys, bkeys, autojunk=False).get_opcodes():
        if tag in ("insert", "replace"):
            anchor = okeys[i2 - 1] if i2 else None
            for j in range(j1, j2):
                if bkeys[j] in O:
                    continue
                if bkeys[j] in Ad:
                    anchor = bkeys[j]
                else:
                    added.append((anchor, bctx[j]))
    apos = {k: i for i, (k, *_) in enumerate(kept)}
    inserts = {}
    for anchor, blk in added:
        if anchor is not None and anchor not in O:
            p = apos[anchor] + 1
        else:
            i = okeys.index(anchor) if anchor is not None else -1
            while i >= 0 and okeys[i] not in apos:  # this side deleted the anchor: the nearest base block before it
                i -= 1
            p = apos[okeys[i]] + 1 if i >= 0 else next((n for n, (k, *_) in enumerate(kept) if k in O), len(kept))
        while p < len(kept) and kept[p][0] not in O and not (kept[p][1] or "").startswith("#"):
            p += 1  # past this side's own additions at the same spot, not into a section it added
        inserts.setdefault(p, []).append(blk)
    final = []
    for p in range(len(kept) + 1):
        final += inserts.get(p, [])
        if p < len(kept) and kept[p][1] is not None:
            final.append(kept[p])
    # The gap between two blocks merges like a block: between the same pair on both sides, the other side's change
    # wins when this side kept the base's. A pair only one side has keeps that side's gap; a pair neither has (a new
    # neighbour) takes the gap that stood before the second block where it came from.
    gaps = lambda side: {(k, side[i + 1][0] if i + 1 < len(side) else None): g for i, (k, _, g) in enumerate(side)}
    gO, gA, gB = gaps(o), gaps(A), gaps(B)
    end = lambda side: side[-1][2] if side else ""
    out = []
    for i, (k, t, g, _, _) in enumerate(final):
        pair = (k, final[i + 1][0] if i + 1 < len(final) else None)
        a, b = gA.get(pair), gB.get(pair)
        if pair[1] is None:  # the file's own ending, whichever block is last
            g = end(B) if end(A) == end(o) else end(A)
        elif a is not None and b is not None:
            g = b if a == gO.get(pair) else a
        elif a is not None or b is not None:
            g = a if a is not None else b
        elif final[i + 1][4] is not None:
            g = final[i + 1][4]
        if i + 1 < len(final) and not t.endswith("\n"):
            t += "\n"
        out.append((k, t + g))
    return "".join(renumber_added(out, {blk[0] for _, blk in added}, adopted)), conflict


def main():
    o, a, b = sys.argv[1:4]
    read = lambda p: open(p, encoding="utf-8").read()
    text, conflict = merge(read(o), read(a), read(b))
    with open(a, "w", encoding="utf-8") as fh:
        fh.write(text)
    sys.exit(1 if conflict else 0)


if __name__ == "__main__":
    main()
