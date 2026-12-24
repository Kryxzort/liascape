#!/usr/bin/env bash
# Hermetic test of `scripts/lwe.sh fetch` after a fetch the network broke: the PKGBUILD's prepare() runs it, and a rerun
# of makepkg keeps its LWE_SRC_CACHE. When one submodule's clone fails, git has already cloned the others without a
# checkout and stops before checking any out; a clone's HEAD is then its default branch, often the pinned commit itself,
# so the next `submodule update` sees it "at the commit" and leaves its folder empty — and a HEAD-only check passes it,
# and the build stops at "does not contain a CMakeLists.txt". Local repos only (file:// submodules), no network:
#   a fork with two submodules, the second unreachable for the first fetch (it must fail), reachable for the second
#   (it must pass, and every submodule's files must be there); then a file deleted in a submodule of the cache, and a
#   third fetch must bring it back or fail, never report it verified.
# Usage: bash scripts/test-lwe-fetch.sh   Last line `RESULT pass=N fail=M`.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
T=$(lp_tmp_make liascape-lwefetch)
trap 'rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-lwefetch- "$rc"' EXIT INT TERM HUP
export HOME="$T/home" GIT_CONFIG_NOSYSTEM=1 GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
mkdir -p "$HOME"
# file:// submodules are refused by default since git 2.38.1
git config --global protocol.file.allow always
git config --global init.defaultBranch main
pass=0
fail=0
check() { # check <name> ok|bad [why]
  if [ "$2" = ok ]; then pass=$((pass + 1)); echo "PASS $1"; else fail=$((fail + 1)); echo "FAIL $1 — $3"; fi
}
mkrepo() { # mkrepo <dir> <file> — a repo with one commit holding <file>
  git init -q "$1" && echo "$2" >"$1/$2" && git -C "$1" add "$2" && git -C "$1" commit -qm "$2"
}
mkrepo "$T/subA" CMakeLists.txt
mkrepo "$T/subB" b.txt
mkrepo "$T/fork" README
BASE=$(git -C "$T/fork" rev-parse HEAD)
git -C "$T/fork" checkout -qb livepaper/next-v2
git -C "$T/fork" submodule -q add "$T/subA" src/External/a
git -C "$T/fork" submodule -q add "$T/subB" src/External/b
git -C "$T/fork" commit -qm subs
REV=$(git -C "$T/fork" rev-parse HEAD)
REPO="$T/repo"
mkdir -p "$REPO/scripts" "$REPO/third_party/lwe"
cp "$ROOT/scripts/lwe.sh" "$REPO/scripts/"
cat >"$REPO/third_party/lwe/PIN" <<PIN
{
  "repo": "$T/fork",
  "branch": "livepaper/next-v2",
  "rev": "$REV",
  "upstream": "$T/fork",
  "base": "$BASE",
  "version": "0.0.1",
  "submodules": {
    "src/External/a": "$(git -C "$T/subA" rev-parse HEAD)",
    "src/External/b": "$(git -C "$T/subB" rev-parse HEAD)"
  }
}
PIN
fetch() { LWE_SRC_CACHE="$T/cache" bash "$REPO/scripts/lwe.sh" fetch >"$T/fetch.log" 2>&1; }
SRC="$T/cache/lwe-$REV"

mv "$T/subB" "$T/subB.away"
if fetch; then check "a broken fetch fails" bad "it passed with submodule b unreachable"; else check "a broken fetch fails" ok; fi
mv "$T/subB.away" "$T/subB"

if fetch; then
  if [ -f "$SRC/src/External/a/CMakeLists.txt" ] && [ -f "$SRC/src/External/b/b.txt" ]; then
    check "the rerun checks every submodule out" ok
  else
    check "the rerun checks every submodule out" bad "verified with an empty submodule: a=[$(ls -A "$SRC/src/External/a" | tr '\n' ' ')] b=[$(ls -A "$SRC/src/External/b" | tr '\n' ' ')]"
  fi
else
  check "the rerun checks every submodule out" bad "the rerun failed: $(tail -2 "$T/fetch.log" | tr '\n' ' ')"
fi

rm -f "$SRC/src/External/a/CMakeLists.txt"
if fetch; then
  if [ -f "$SRC/src/External/a/CMakeLists.txt" ]; then check "a cache missing a file is repaired" ok
  else check "a cache missing a file is repaired" bad "verified without src/External/a/CMakeLists.txt"; fi
else
  check "a cache missing a file is repaired" ok
fi
echo "RESULT pass=$pass fail=$fail"
[ "$fail" = 0 ]
