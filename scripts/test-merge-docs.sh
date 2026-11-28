#!/usr/bin/env bash
# The docs merge driver (scripts/merge-docs.py) in a throwaway repo: a rebase where the target added Queued items next
# to an item the branch built and deleted (the conflict git's line merge stops on), both sides adding decisions at the
# top, an added item whose number the target already uses, a real conflict (both changed one item), and a rebase whose
# replayed commit deleted a section's last item and added two in its place while the target added one right after it.
# The driver alone: a renumbering or a final newline is no edit, an item both sides added differently conflicts, an
# item under a heading both added stays under it, the file's ending merges three-way, a renumbering never makes two
# items share a number.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
T=$(mktemp -d); trap 'rm -rf "$T"' EXIT
fail=0; ok() { echo "PASS $1"; }; bad() { echo "FAIL $1"; fail=1; }
cd "$T"; git init -q -b main; git config user.email t@t; git config user.name t
git config merge.liascape-docs.driver "python3 $ROOT/scripts/merge-docs.py %O %A %B"
mkdir docs; printf 'docs/TODO.md merge=liascape-docs\ndocs/decisions.md merge=liascape-docs\n' > .gitattributes
cat > docs/TODO.md <<'T'
# TODO

## Queued (in order)
8. [ ] Item eight.
       More of eight.

9. [ ] Item nine, the one the branch builds.
       Its second line.

10. [ ] Item ten.

## UI
- [ ] A UI thing.
T
cat > docs/decisions.md <<'T'
# Decisions

Intro line.

### Old decision — 2026-11-01
Body.
T
git add -A; git commit -qm base
git checkout -qb branch
python3 - <<'P'
p='docs/TODO.md'; s=open(p).read()
s=s.replace("9. [ ] Item nine, the one the branch builds.\n       Its second line.\n\n","")
s=s.replace("10. [ ] Item ten.\n","10. [ ] Item ten.\n\n11. [ ] Branch follow-up.\n")
s=s.replace("- [ ] A UI thing.\n","- [ ] A UI thing.\n- [ ] Branch UI leftover.\n")
open(p,'w').write(s)
p='docs/decisions.md'; s=open(p).read()
s=s.replace("### Old decision","### Branch decision — 2026-11-27\nBranch body.\n\n### Old decision")
open(p,'w').write(s)
P
git commit -qam "branch work"
git checkout -q main
python3 - <<'P'
p='docs/TODO.md'; s=open(p).read()
s=s.replace("9. [ ] Item nine, the one the branch builds.\n       Its second line.\n","9. [ ] Item nine, the one the branch builds.\n       Its second line.\n\n10. [ ] Main's new item next to nine.\n")
s=s.replace("10. [ ] Item ten.\n","11. [ ] Item ten.\n\n12. [ ] Main's later item.\n")
s=s.replace("10. [ ] Main's new item","10. [ ] Main's new item")
open(p,'w').write(s)
p='docs/decisions.md'; s=open(p).read()
s=s.replace("### Old decision","### Main decision — 2026-11-27\nMain body.\n\n### Old decision")
open(p,'w').write(s)
P
git commit -qam "main work"
git checkout -q branch
if git rebase -q main >/dev/null 2>&1; then ok "rebase completes without stopping"; else bad "rebase stopped"; git rebase --abort; fi
todo=$(cat docs/TODO.md); dec=$(cat docs/decisions.md)
grep -q 'Item nine' <<<"$todo" && bad "the item the branch deleted came back" || ok "the built item stays deleted"
grep -q "Main's new item next to nine" <<<"$todo" && grep -q "Main's later item" <<<"$todo" && ok "the target's new items kept" || bad "a target item lost"
grep -q '^13\. \[ \] Branch follow-up' <<<"$todo" && ok "the branch's item takes the next free number (13)" || bad "numbering: $(grep -n 'Branch follow-up' <<<"$todo")"
grep -q 'Branch UI leftover' <<<"$todo" && ok "the branch's UI leftover kept" || bad "UI leftover lost"
grep -q '<<<<<<<' <<<"$todo$dec" && bad "conflict markers left" || ok "no markers"
grep -q 'Branch decision' <<<"$dec" && grep -q 'Main decision' <<<"$dec" && grep -q 'Old decision' <<<"$dec" && ok "both decisions kept" || bad "a decision lost"
# A real conflict: both sides change the same item differently.
git checkout -q main; sed -i 's/Item eight\./Item eight, main wording./' docs/TODO.md; git commit -qam m2
git checkout -q branch; sed -i 's/Item eight\./Item eight, branch wording./' docs/TODO.md; git commit -qam b2
if git rebase -q main >/dev/null 2>&1; then bad "a real conflict went through"; else
  grep -q '<<<<<<< ours' docs/TODO.md && ok "a real conflict stops with markers on that item only" || bad "no markers on the real conflict"
  git rebase --abort; fi

# A rebase where the replayed commit deleted the section's last item (16) and added 18 and 19 in its place, while the
# target added 17 right after 16 (so 16 no longer ends with the section's blank line there). The deletion must hold
# and 18, 19 follow 17, in the Queued section, with no stray blank line. Items worded like real ones: two-word items
# look alike enough to the edit matcher that 18 would count as 16 rewritten.
I15='15. [ ] The sidebar keeps its scroll position when the page reloads.
       Pin it in probe-sidebar.'
I16='16. [ ] A quality change re-encodes only the cards on screen.
       Pin it in test-clip-sweep.sh.'
I17='17. [ ] Previews go on being made after a quit.'
I18='18. [ ] The idle shrink keeps the widest box any view asked for.
       Pin it in probe-libops.'
I19='19. [ ] Measure the scroll while the queue encodes.'
todo() { printf '# TODO\n\n## Queued\n'; printf '%s\n' "$@"; printf '\n## Backlog\n- [ ] Later.\n'; }
R2="$T/r2"; mkdir "$R2"; cd "$R2"; git init -q -b main; git config user.email t@t; git config user.name t
git config merge.liascape-docs.driver "python3 $ROOT/scripts/merge-docs.py %O %A %B"
mkdir docs; printf 'docs/TODO.md merge=liascape-docs\n' > .gitattributes
todo "$I15" "$I16" > docs/TODO.md; git add .gitattributes docs/TODO.md; git commit -qm base
git checkout -qb branch; todo "$I15" "$I18" "$I19" > docs/TODO.md; git commit -qm "branch builds 16" docs/TODO.md
built=$(git rev-parse HEAD)
git checkout -q main; todo "$I15" "$I16" "$I17" > docs/TODO.md; git commit -qm "main adds 17" docs/TODO.md
want=$(todo "$I15" "$I17" "$I18" "$I19")
git checkout -q branch
if git rebase -q main >/dev/null 2>&1; then ok "rebase over a neighbour's addition completes"; else bad "rebase over a neighbour's addition stopped"; git rebase --abort; fi
got=$(cat docs/TODO.md)
grep -q 'only the cards on screen' <<<"$got" && bad "the deleted 16 came back (its neighbour's addition counted as an edit)" || ok "the deleted 16 stays deleted"
[ "$got" = "$want" ] && ok "18 and 19 follow 17 in Queued, no stray blank" || { bad "order or spacing"; diff <(echo "$want") <(echo "$got") || true; }
# The same two commits merged the other way (the branch's side current): 16 gone, every item in Queued, no stray blank.
git checkout -q -b back "$built"
if git merge -q --no-edit main >/dev/null 2>&1; then ok "merging the target into the branch completes"; else bad "merge stopped"; git merge --abort; fi
got=$(cat docs/TODO.md)
grep -q 'only the cards on screen' <<<"$got" && bad "merge: 16 came back" || ok "merge: 16 stays deleted"
mwant=$(todo "$I15" "$I18" "$I19" "$I17")
[ "$got" = "$mwant" ] && ok "merge: the target's 17 after the branch's own additions, in Queued" \
  || { bad "merge: order or spacing"; diff <(echo "$mwant") <(echo "$got") || true; }

# The driver on its own (%O %A %B files, the result in %A): drv <name> <want exit> <base> <ours> <theirs> <want>.
H='# TODO\n\n## Queued\n'
drv() {
  local d="$T/drv-$1"; mkdir "$d"; printf '%b' "$3" > "$d/o"; printf '%b' "$4" > "$d/a"; printf '%b' "$5" > "$d/b"
  local rc=0; python3 "$ROOT/scripts/merge-docs.py" "$d/o" "$d/a" "$d/b" || rc=$?
  printf '%b' "$6" > "$d/want"  # byte for byte: a lost final newline or an extra blank line at the end is a failure
  if [ "$rc" = "$2" ] && cmp -s "$d/want" "$d/a"; then ok "$1"
  else bad "$1 (exit $rc)"; diff "$d/want" "$d/a" || true; fi
}
drv "the other side's new ending survives this side's appended item" 0 \
  "${H}- [ ] Keep.\n\n" "${H}- [ ] Keep.\n- [ ] Ours.\n\n" "${H}- [ ] Keep.\n\n\n" "${H}- [ ] Keep.\n- [ ] Ours.\n\n\n"
drv "the other side's renumbering onto a number this side added keeps this side's number" 0 \
  "${H}1. [ ] One.\n2. [ ] Two.\n" "${H}1. [ ] One.\n2. [ ] Two.\n3. [ ] Ours.\n" "${H}1. [ ] One.\n3. [ ] Two.\n" \
  "${H}1. [ ] One.\n2. [ ] Two.\n3. [ ] Ours.\n"
drv "a renumbering put back for a clash puts back the one its old number then clashes with" 0 \
  "${H}1. [ ] One.\n2. [ ] Two.\n" "${H}1. [ ] One.\n2. [ ] Two.\n3. [ ] Ours.\n" "${H}2. [ ] One.\n3. [ ] Two.\n" \
  "${H}1. [ ] One.\n2. [ ] Two.\n3. [ ] Ours.\n"
drv "an item this side only renumbered and the other deleted stays deleted" 0 \
  "${H}1. [ ] Keep.\n2. [ ] Gone.\n" "${H}1. [ ] Keep.\n3. [ ] Gone.\n" "${H}1. [ ] Keep.\n" "${H}1. [ ] Keep.\n"
drv "the other side's renumbering is taken, with this side's edit" 0 \
  "${H}1. [ ] Keep.\n2. [ ] Moved.\n" "${H}1. [ ] Keep.\n2. [ ] Moved, ours.\n" "${H}1. [ ] Keep.\n5. [ ] Moved.\n" \
  "${H}1. [ ] Keep.\n5. [ ] Moved, ours.\n"
drv "an item with no final newline that this side appended after, the other deleted, stays deleted" 0 \
  "${H}- [ ] Keep.\n- [ ] Old." "${H}- [ ] Keep.\n- [ ] Old.\n- [ ] New." "${H}- [ ] Keep." "${H}- [ ] Keep.\n- [ ] New."
drv "the same item added on both sides with different text is a conflict" 1 \
  "${H}1. [ ] Keep.\n" "${H}1. [ ] Keep.\n2. [ ] New.\n       Ours.\n" "${H}1. [ ] Keep.\n2. [ ] New.\n       Theirs.\n" \
  "${H}1. [ ] Keep.\n<<<<<<< ours\n2. [ ] New.\n       Ours.\n=======\n2. [ ] New.\n       Theirs.\n>>>>>>> theirs\n"
drv "the same item added on both sides with the same text is kept once" 0 \
  "${H}1. [ ] Keep.\n" "${H}1. [ ] Keep.\n2. [ ] New.\n" "${H}1. [ ] Keep.\n2. [ ] New.\n" "${H}1. [ ] Keep.\n2. [ ] New.\n"
drv "the other side's item under a heading both added goes under it" 0 \
  "${H}- [ ] Keep.\n" "${H}- [ ] Keep.\n\n## Later\n- [ ] Ours.\n" "${H}- [ ] Keep.\n\n## Later\n- [ ] Theirs.\n" \
  "${H}- [ ] Keep.\n\n## Later\n- [ ] Ours.\n- [ ] Theirs.\n"
[ $fail = 0 ] && echo "RESULT ok" || { echo "RESULT fail"; exit 1; }
