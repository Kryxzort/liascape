#!/usr/bin/env bash
# scripts/aur-publish.sh without the AUR (a local bare repository stands in for it; nothing is ever pushed):
#   1. --check passes on the repo's PKGBUILD and .SRCINFO, and fails on a .SRCINFO that lost a line;
#   2. staging commits PKGBUILD and .SRCINFO on top of the AUR's latest, also when another checkout published since this
#      one was cloned (a commit on the stale HEAD would be refused on push), keeps a commit not yet pushed, and refuses
#      a checkout with changes of its own (they would ride along into the package commit) or one whose AUR can't be
#      fetched (a commit on what it last saw would be refused on push).
#
#   bash scripts/test-aur-publish.sh   (makepkg runs in the Arch tree of scripts/rootfs.sh where it isn't installed; the
#   first run downloads that tree). LIASCAPE_KEEP_TMP=1 keeps the temp folder.
set -uo pipefail
case "${1:-}" in -h|--help) sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;; esac
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
. "$ROOT/scripts/test-lock.sh"
. "$ROOT/scripts/test-tmp.sh"

T="$(mktemp -d /tmp/liascape-aur-XXXXXX)"
cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" /tmp/liascape-aur- "$rc"; }
trap cleanup EXIT INT TERM HUP
fails=0
ok() { echo "ok   $*"; }
bad() { echo "FAIL $*"; fails=$((fails + 1)); }
g() { git -c user.name=test -c user.email=test@example.invalid -c init.defaultBranch=master "$@"; }
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.invalid GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.invalid

echo "== --check"
bash "$ROOT/scripts/aur-publish.sh" --check > "$T/check.log" 2>&1 && ok "the repo's .SRCINFO matches its PKGBUILD" \
  || bad "--check on the repo: $(tail -3 "$T/check.log")"
# a copy of the scripts folder with one line of .SRCINFO gone
mkdir -p "$T/r/scripts"; cp "$ROOT/scripts/aur-publish.sh" "$ROOT/scripts/rootfs.sh" "$ROOT/scripts/PKGBUILD" "$T/r/scripts/"
grep -v 'makedepends = zlib' "$ROOT/scripts/.SRCINFO" > "$T/r/scripts/.SRCINFO"
cmp -s "$ROOT/scripts/.SRCINFO" "$T/r/scripts/.SRCINFO" && bad "the stale .SRCINFO is the same file (proved nothing)"
bash "$T/r/scripts/aur-publish.sh" --check > "$T/stale.log" 2>&1 && bad "--check passed a .SRCINFO that lost a line" \
  || ok "--check refuses a stale .SRCINFO"

echo "== staging"
# the AUR, a checkout that published from elsewhere, and this script's cached checkout, cloned before that publish
g init -q --bare "$T/aur.git"
g clone -q "$T/aur.git" "$T/other" 2>/dev/null
echo first > "$T/other/PKGBUILD"; g -C "$T/other" add PKGBUILD; g -C "$T/other" commit -qm first; g -C "$T/other" push -q origin HEAD:master
g clone -q "$T/aur.git" "$T/cache"
echo second > "$T/other/PKGBUILD"; g -C "$T/other" commit -qam second; g -C "$T/other" push -q origin HEAD:master
LIASCAPE_AUR_DIR="$T/cache" bash "$ROOT/scripts/aur-publish.sh" > "$T/stage.log" 2>&1 || bad "staging: $(tail -3 "$T/stage.log")"
# against the AUR's own master, not the checkout's origin/master: a staging that never fetched would leave that behind too
if ! g -C "$T/cache" merge-base --is-ancestor "$(g -C "$T/aur.git" rev-parse master)" HEAD 2>/dev/null; then
  bad "the staged commit doesn't sit on the AUR's latest (a push would be refused)"
elif [ "$(g -C "$T/cache" rev-parse HEAD)" = "$(g -C "$T/cache" rev-parse origin/master)" ]; then
  bad "nothing was staged (proved nothing)"
else
  ok "staged on the AUR's latest after another checkout published"
fi
cmp -s "$T/cache/PKGBUILD" "$ROOT/scripts/PKGBUILD" && cmp -s "$T/cache/.SRCINFO" "$ROOT/scripts/.SRCINFO" \
  && [ -z "$(g -C "$T/cache" status --porcelain)" ] && ok "PKGBUILD and .SRCINFO committed as the repo has them" \
  || bad "the staged checkout doesn't hold the repo's PKGBUILD and .SRCINFO committed"
staged="$(g -C "$T/cache" rev-parse HEAD)"
LIASCAPE_AUR_DIR="$T/cache" bash "$ROOT/scripts/aur-publish.sh" > "$T/again.log" 2>&1 || bad "staging again: $(tail -3 "$T/again.log")"
[ "$(g -C "$T/cache" rev-parse HEAD)" = "$staged" ] && ok "staging again keeps the commit not yet pushed" \
  || bad "staging again lost or rewrote the unpushed commit"
# a file someone left staged in the checkout must not ride along into the package commit
echo junk > "$T/cache/stray.txt"; g -C "$T/cache" add stray.txt
LIASCAPE_AUR_DIR="$T/cache" bash "$ROOT/scripts/aur-publish.sh" > "$T/dirty.log" 2>&1 && bad "staging over a dirty checkout went ahead" \
  || ok "staging refuses a checkout with changes of its own"
g -C "$T/cache" ls-tree -r --name-only HEAD | grep -qx stray.txt && bad "the stray file was committed for the AUR"
# an AUR that can't be reached (offline, its key refused): nothing staged on what the checkout last saw
g clone -q "$T/aur.git" "$T/cache2"; g -C "$T/cache2" remote set-url origin "$T/gone.git"
before="$(g -C "$T/cache2" rev-parse HEAD)"
LIASCAPE_AUR_DIR="$T/cache2" bash "$ROOT/scripts/aur-publish.sh" > "$T/offline.log" 2>&1 && bad "staging went ahead without the AUR's latest" \
  || ok "staging refuses when the AUR can't be fetched"
[ "$(g -C "$T/cache2" rev-parse HEAD)" = "$before" ] || bad "staging committed on a checkout it couldn't fetch"
[ "$(g -C "$T/aur.git" rev-parse master)" = "$(g -C "$T/other" rev-parse HEAD)" ] && ok "nothing was pushed" \
  || bad "the AUR stand-in changed: something was pushed"

echo
[ "$fails" = 0 ] && echo "PASS: test-aur-publish" || echo "FAIL: test-aur-publish ($fails)"
[ "$fails" = 0 ]
