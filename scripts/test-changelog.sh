#!/usr/bin/env bash
# The `Changelog:` trailers and the CHANGELOG.md written from them, in throwaway git repositories (no network, nothing
# of this clone changes):
#  - scripts/git-hooks/commit-msg: a commit Claude co-wrote needs `Changelog: Added|Changed|Fixed|Removed: <sentence>`
#    (one or more) or `Changelog: none`, where git reads it as a trailer; a person's commit needs none, but a malformed one
#    is refused there too; fixup!, Merge and Revert titles are left alone;
#  - scripts/changelog.sh: the sections, their order and links, `none` left out, reverted commits left out, commits with no
#    trailer named, a second run adding nothing, a hand-written section added to, no tag yet, what it refuses;
#  - this repository: CHANGELOG.md has the version the app stamps, and every manifest carries that one version.
# Usage: scripts/test-changelog.sh    LIASCAPE_KEEP_TMP=1 keeps the temp folder.
# Needs: git, python3. Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
T=$(lp_tmp_make liascape-changelog)
cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-changelog- "$rc"; }
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
PASS=0; FAIL=0
ok() { echo "PASS  $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL  $1"; FAIL=$((FAIL + 1)); }
# no config of the machine's, and none of the variables a hook run leaves behind: every git here is this folder's own
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null HOME=$T
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t.invalid
CO='Co-Authored-By: Claude Opus 5.5, effort high <noreply@anthropic.com>'

echo "== the commit-msg hook"
H=$T/hook; git init -q -b main "$H"; git -C "$H" config core.hooksPath "$ROOT/scripts/git-hooks"
commit() { printf '%s\n' "$1" > "$T/msg.txt"; git -C "$H" commit -q --allow-empty -F "$T/msg.txt" > "$T/hook.txt" 2>&1; }
takes() { if commit "$2"; then ok "takes $1"; else bad "refuses $1: $(head -2 "$T/hook.txt" | tr '\n' ' ')"; fi; }
refuses() { # name, message, what the refusal says
  if commit "$2"; then bad "takes $1"
  elif grep -qF -- "$3" "$T/hook.txt"; then ok "refuses $1"; else bad "refuses $1 for another reason: $(head -2 "$T/hook.txt" | tr '\n' ' ')"; fi
}
for k in Added Changed Fixed Removed; do takes "$k" "Do A Thing"$'\n\nWhy.\n\n'"Changelog: $k: A thing a user sees."$'\n'"$CO"; done
takes "none" $'Do A Thing\n\nChangelog: none\n'"$CO"
takes "two lines of it" $'Do A Thing\n\nChangelog: Added: A.\nChangelog: Fixed: B.\n'"$CO"
takes "a sentence folded over two lines" $'Do A Thing\n\nChangelog: Added: A long\n  sentence.\n'"$CO"
takes "it after the co-author line" $'Do A Thing\n\n'"$CO"$'\nChangelog: none'
takes "a body that talks about trailers" $'Do A Thing\n\nA `Changelog: Improved: x` line is refused.\n\nChangelog: none\n'"$CO"
takes "a person's commit without one" $'Do A Thing\n\nWhy.'
takes "a fixup without one" $'fixup! Do A Thing\n\n'"$CO"
takes "a Revert without one" $'Revert "Do A Thing"\n\nThis reverts commit 0.\n\n'"$CO"
refuses "a Claude commit without one" $'Do A Thing\n\nWhy.\n\n'"$CO" "needs a Changelog trailer"
refuses "a Claude-Agent commit without one" $'Do A Thing\n\nClaude-Agent: claude-opus-5-5, effort high, work' "needs a Changelog trailer"
refuses "an unknown kind" $'Do A Thing\n\nChangelog: Improved: A.\n'"$CO" "Changelog: Improved: A."
refuses "a kind in lower case" $'Do A Thing\n\nChangelog: added: A.\n'"$CO" "Changelog: added: A."
refuses "a kind with no sentence" $'Do A Thing\n\nChangelog: Added:\n'"$CO" "Changelog: Added:"
refuses "an empty one" $'Do A Thing\n\nChangelog:\n'"$CO" "Changelog:"
refuses "none beside an entry" $'Do A Thing\n\nChangelog: none\nChangelog: Added: A.\n'"$CO" "none stands alone"
refuses "one git doesn't read (its own paragraph)" $'Do A Thing\n\nChangelog: Added: A.\n\n'"$CO" "last paragraph"
refuses "a person's malformed one" $'Do A Thing\n\nChangelog: Improved: A.' "Changelog: Improved: A."

echo "== the changelog"
R=$T/repo; git init -q -b main "$R"; mkdir -p "$R/scripts"; cp "$ROOT/scripts/changelog.sh" "$R/scripts/" 2>/dev/null
run() { (cd "$R" && bash scripts/changelog.sh "$@") > "$T/out.txt" 2> "$T/err.txt"; }
c() { printf '%s\n' "$1" > "$T/msg.txt"; git -C "$R" commit -q --allow-empty -F "$T/msg.txt"; }
same() { if [ "$(cat "$R/CHANGELOG.md" 2>/dev/null)" = "$2" ]; then ok "$1"; else bad "$1: $(diff <(echo "$2") "$R/CHANGELOG.md" 2>&1 | head -20)"; fi; }
says() { if grep -qF -- "$2" "$T/err.txt"; then ok "$1"; else bad "$1: $(head -5 "$T/out.txt" "$T/err.txt" | tr '\n' ' ')"; fi; }

c $'Base\n\nChangelog: Added: From before the changelog.'
if run 0.1.0; then bad "ran with no tag and no CHANGELOG.md"; else says "no tag and no CHANGELOG.md → refused, says what to pass" "--from"; fi
# the first release: a hand-written section, then commits with trailers before the tag
echo '# Changelog

What changed for someone using Liascape.

## [0.1.0] - Unreleased

### Added

- Hand-written, kept as it is.

[0.1.0]: https://github.com/Kryxzort/liascape/releases/tag/v0.1.0' > "$R/CHANGELOG.md"
git -C "$R" add CHANGELOG.md; c $'Write The First Changelog\n\nChangelog: none'
c $'Fix It\n\nChangelog: Fixed: A fix before the tag.\n'"$CO"
c $'Add One\n\nChangelog: Added: A thing added before the tag.\nChangelog: Changed: A change before the tag.\nChangelog: Removed: A removal before the tag.\n'"$CO"
run 0.1.0 --date 2027-01-02
WANT='# Changelog

What changed for someone using Liascape.

## [0.1.0] - 2027-01-02

### Added

- Hand-written, kept as it is.
- A thing added before the tag.

[0.1.0]: https://github.com/Kryxzort/liascape/releases/tag/v0.1.0'
same "no tag → the Added lines since CHANGELOG.md was added join the hand-written section, dated; Changed, Fixed and Removed stay out (a first release has no earlier users)" "$WANT"
says "the lines a first release leaves out are counted" "3 Changed, Fixed or Removed"
run 0.1.0 --date 2027-01-02; same "a second run adds nothing" "$WANT"
git -C "$R" add CHANGELOG.md; c $'Date It\n\nChangelog: none'; git -C "$R" tag v0.1.0

c $'Add A\n\nChangelog: Added: First new thing.\nChangelog: Changed: A changed thing.\n'"$CO"
c $'Inner Work\n\nChangelog: none\n'"$CO"
c $'Remove B\n\nChangelog: Removed: An old thing.\n'"$CO"
c $'Add C\n\nChangelog: Added: A long\n  entry.\n'"$CO"
c $'Add D\n\nChangelog: Added: Taken back again.\n'"$CO"
d=$(git -C "$R" rev-parse HEAD); c $'Revert "Add D"\n\nThis reverts commit '"$d."$'\n\nChangelog: Removed: What was taken back again.'
c $'Add E\n\nChangelog: Added: Back after all.\n'"$CO"
e=$(git -C "$R" rev-parse HEAD); c $'Revert "Add E"\n\nThis reverts commit '"$e."
r=$(git -C "$R" rev-parse HEAD); c $'Reapply "Add E"\n\nThis reverts commit '"$r."
c $'By A Person\n\nNo trailer.'
before=$(cat "$R/CHANGELOG.md")
run 0.2.0 --date 2027-02-03 --print
if [ "$(cat "$R/CHANGELOG.md")" = "$before" ] && grep -qx -- '- First new thing.' "$T/out.txt"; then ok "--print prints it and writes nothing"; else bad "--print: $(head -5 "$T/out.txt" "$T/err.txt" | tr '\n' ' ')"; fi
run 0.2.0 --date 2027-02-03
same "a new section on top: kinds in order, none and reverted commits left out, links" '# Changelog

What changed for someone using Liascape.

## [0.2.0] - 2027-02-03

### Added

- First new thing.
- A long entry.
- Back after all.

### Changed

- A changed thing.

### Removed

- An old thing.

## [0.1.0] - 2027-01-02

### Added

- Hand-written, kept as it is.
- A thing added before the tag.

[0.2.0]: https://github.com/Kryxzort/liascape/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/Kryxzort/liascape/releases/tag/v0.1.0'
if [ "$(sed -n 's/^  [0-9a-f]* //p' "$T/err.txt")" = "By A Person" ]; then ok "a commit with no trailer is named, a revert or a none commit isn't"
else bad "the commits named as missing their trailer: $(head -8 "$T/err.txt" | tr '\n' ' ')"; fi
git -C "$R" add CHANGELOG.md; c $'Write 0.2.0\n\nChangelog: none'
c $'Add F\n\nChangelog: Changed: F differently.\nChangelog: Fixed: F itself.\n'"$CO"
f=$(git -C "$R" rev-parse HEAD); two=$(cat "$R/CHANGELOG.md"); run 0.2.0
grep -qx -- '- F itself.' "$R/CHANGELOG.md" || bad "precondition: F isn't in the section — this proved nothing"
c $'Revert "Add F"\n\nThis reverts commit '"$f."; run 0.2.0
same "a commit reverted after its entry was written → the entry goes, hand-written ones and the other kinds stay" "$two"
if run nonsense; then bad "took a version that isn't x.y.z"; else says "a version that isn't x.y.z → refused" "x.y.z"; fi
if run 0.1.0; then bad "took a version already tagged"; else says "a version already tagged → refused" "already tagged"; fi

echo "== this repository"
V=$(sed -n 's/^ *"version": "\(.*\)",$/\1/p' "$ROOT/app/ui/package.json" | head -1)
if grep -q "^## \[$V\] - " "$ROOT/CHANGELOG.md" 2>/dev/null; then ok "CHANGELOG.md has a section for the version the app stamps ($V)"; else bad "CHANGELOG.md has no section for $V"; fi
# every place a version is stamped, as `file version` lines (a package lock carries the app's own version twice)
stamped() {
  local f d
  for f in app/ui/package.json app/ui/package-lock.json app/shell/package.json app/shell/package-lock.json; do
    sed -n '1,12s/^ *"version": "\(.*\)",$/\1/p' "$ROOT/$f" | sed "s|^|$f |"
  done
  for d in src/player src/tray; do
    sed -n 's/^version = "\(.*\)"$/\1/p' "$ROOT/$d/Cargo.toml" | head -1 | sed "s|^|$d/Cargo.toml |"
    sed -n '/^name = "liascape-/{n;s/^version = "\(.*\)"$/\1/p;}' "$ROOT/$d/Cargo.lock" | sed "s|^|$d/Cargo.lock |"
  done
  f=$(cd "$ROOT" && echo src/backend/*.csproj)
  echo "$f $(sed -n 's/^ *<Version>\(.*\)<\/Version>$/\1/p' "$ROOT/$f")"
}
n=$(stamped | wc -l); off=$(stamped | grep -v " $V\$")
if [ "$n" = 11 ] && [ -z "$off" ]; then ok "every place that stamps a version carries $V"; else bad "versions ($n places, 11 wanted) that aren't $V: $(tr '\n' ';' <<<"$off")"; fi

echo "RESULT pass=$PASS fail=$FAIL"
[ "$FAIL" = 0 ]
