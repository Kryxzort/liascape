#!/usr/bin/env bash
# The AUR package liascape-git from scripts/PKGBUILD. Uploading is the maintainer's own step: it pushes as their AUR
# account, over the SSH key registered there.
#
#   bash scripts/aur-publish.sh --check   .SRCINFO is what makepkg makes of the PKGBUILD (the AUR reads only .SRCINFO);
#                                         no network, nothing written outside a temp folder
#   bash scripts/aur-publish.sh           --check, then stage the AUR's git checkout of liascape-git with PKGBUILD and
#                                         .SRCINFO committed, and show the commit
#   bash scripts/aur-publish.sh --push    all of that, then push it to the AUR
#
# Where makepkg isn't installed (NixOS, Debian…) the check runs it in an Arch tree (scripts/rootfs.sh, made once in
# ~/.cache/liascape/rootfs/arch). The checkout lives in $LIASCAPE_AUR_DIR (default ~/.cache/liascape/aur/liascape-git).
# Regenerate .SRCINFO after editing the PKGBUILD: `makepkg --printsrcinfo > .SRCINFO` in scripts/.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
PKG=liascape-git
URL="ssh://aur@aur.archlinux.org/$PKG.git"
DIR="${LIASCAPE_AUR_DIR:-$HOME/.cache/liascape/aur/$PKG}"

MODE=stage
case "${1:-}" in
  "") ;;
  --check) MODE=check ;;
  --push) MODE=push ;;
  -h|--help) sed -n '2,14p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
  *) echo "aur-publish.sh: unknown option '$1' (see --help)" >&2; exit 2 ;;
esac
die() { echo "aur-publish.sh: $*" >&2; exit 1; }

srcinfo() { # what makepkg makes of the PKGBUILD (makepkg won't run as root: as nobody in the Arch tree)
  if command -v makepkg >/dev/null 2>&1; then
    local t; t="$(mktemp -d)"; cp "$ROOT/scripts/PKGBUILD" "$t/"
    (cd "$t" && makepkg --printsrcinfo); rm -rf "$t"
  else
    bash "$ROOT/scripts/rootfs.sh" fetch arch >&2
    bash "$ROOT/scripts/rootfs.sh" run --no-net --ro-bind "$ROOT/scripts:/pkg" arch -- bash -c \
      'mkdir /tmp/p && cp /pkg/PKGBUILD /tmp/p/ && chown -R nobody /tmp/p && cd /tmp/p && runuser -u nobody -- makepkg --printsrcinfo'
  fi
}
got="$(srcinfo)" || die "makepkg --printsrcinfo failed"
diff -u "$ROOT/scripts/.SRCINFO" <(printf '%s\n' "$got") >&2 \
  || die "scripts/.SRCINFO is not what the PKGBUILD gives (above): regenerate it, then commit both"
echo "ok: scripts/.SRCINFO matches scripts/PKGBUILD"
[ "$MODE" = check ] && exit 0

if [ ! -d "$DIR/.git" ]; then
  mkdir -p "$(dirname "$DIR")"
  # a package the AUR doesn't have yet clones as an empty repository (git warns, and the first push creates it)
  git clone "$URL" "$DIR"
fi
# the commit holds the index whole: anything else changed or staged here would go to the AUR with the package
[ -z "$(git -C "$DIR" status --porcelain)" ] || die "$DIR has changes of its own (git -C $DIR status): settle them first"
# a fetch that fails (offline, the key refused) stages nothing: a commit on what this checkout last saw may not sit on
# the AUR's latest. Guard: scripts/test-aur-publish.sh
git -C "$DIR" fetch -q origin || die "couldn't fetch the AUR's latest (git -C $DIR fetch origin): nothing staged"
# stage on the AUR's latest: one published from another checkout leaves this one behind, and a commit on a stale HEAD
# would be refused on push. Commits not yet pushed stay.
if git -C "$DIR" rev-parse -q --verify origin/master >/dev/null; then
  if ! git -C "$DIR" rev-parse -q --verify HEAD >/dev/null; then
    git -C "$DIR" checkout -q -B master origin/master
  elif git -C "$DIR" merge-base --is-ancestor HEAD origin/master; then
    git -C "$DIR" merge -q --ff-only origin/master
  elif ! git -C "$DIR" merge-base --is-ancestor origin/master HEAD; then
    die "$DIR and the AUR both have commits the other lacks: settle that checkout by hand first"
  fi
fi
cp "$ROOT/scripts/PKGBUILD" "$DIR/PKGBUILD"
cp "$ROOT/scripts/.SRCINFO" "$DIR/.SRCINFO"
git -C "$DIR" add PKGBUILD .SRCINFO
if git -C "$DIR" diff --cached --quiet; then
  echo "the AUR checkout already holds this PKGBUILD"
else
  git -C "$DIR" commit -q -m "Update from Liascape $(git -C "$ROOT" rev-parse --short HEAD)"
fi
git -C "$DIR" log --stat -1
if [ "$MODE" = push ]; then
  # the AUR accepts only its master branch
  git -C "$DIR" push origin HEAD:master
  echo "pushed: https://aur.archlinux.org/packages/$PKG"
else
  echo "staged in $DIR; upload it with: bash scripts/aur-publish.sh --push"
fi
