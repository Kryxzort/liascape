#!/usr/bin/env bash
# Other distros' root filesystems, entered without root: the AppImage builds in an old Ubuntu (its glibc is the oldest the
# image runs on) and is tested in distros that have no mpv, FFmpeg or SDL2; the Arch package is tested in Arch. No
# container engine: `unshare` gives a user namespace with the subordinate ids of /etc/subuid mapped (so apt and pacman
# can hand files to their own users), a mount and pid namespace, and the tree is entered with chroot.
#
#   rootfs.sh fetch <distro>              download and unpack <distro> once (checked against its published sha256)
#   rootfs.sh clone <distro> <name>       a throwaway copy of <distro>, for one test
#   rootfs.sh run [opts] <name> -- CMD…   run CMD as root inside <name>; opts:
#       --bind HOST:GUEST                 bind a host folder (read-write); repeatable
#       --ro-bind HOST:GUEST              …read-only
#       --no-net                          its own network namespace with only loopback (nothing reaches the network)
#   rootfs.sh rm <name>                   delete <name> (its files belong to the namespace's ids, so `rm` from outside can't)
#   rootfs.sh path <name>                 where <name> lives
#
# <distro>: ubuntu-22.04, ubuntu-24.04, arch. Trees live in $LIASCAPE_ROOTFS_DIR (default ~/.cache/liascape/rootfs).
# LIASCAPE_RESOLV_CONF (default /etc/resolv.conf): the resolver list a tree gets at every run.
# Root inside is the calling user outside: what CMD writes to a bound folder belongs to them. Inside the chroot /run is the
# tree's own, so no host daemon socket (nscd, the session bus) is reachable from it.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
DIR="${LIASCAPE_ROOTFS_DIR:-$HOME/.cache/liascape/rootfs}"
READY=.rootfs-ready   # written last: a tree without it is half-made and fetched again

die() { echo "rootfs.sh: $*" >&2; exit 1; }
usage() { sed -n '2,19p' "$0" | sed 's/^# \{0,1\}//'; exit "${1:-0}"; }

# <distro> → "<url of the tarball> <url of its sha256 list> <top folder inside the tarball, or .>"
source_of() {
  case "$1" in
    ubuntu-22.04) echo "https://cdimage.ubuntu.com/ubuntu-base/releases/22.04/release/ubuntu-base-22.04.5-base-amd64.tar.gz https://cdimage.ubuntu.com/ubuntu-base/releases/22.04/release/SHA256SUMS ." ;;
    ubuntu-24.04) echo "https://cdimage.ubuntu.com/ubuntu-base/releases/24.04/release/ubuntu-base-24.04.5-base-amd64.tar.gz https://cdimage.ubuntu.com/ubuntu-base/releases/24.04/release/SHA256SUMS ." ;;
    arch) echo "https://geo.mirror.pkgbuild.com/iso/latest/archlinux-bootstrap-x86_64.tar.zst https://geo.mirror.pkgbuild.com/iso/latest/sha256sums.txt root.x86_64" ;;
    *) die "unknown distro '$1' (ubuntu-22.04, ubuntu-24.04, arch)" ;;
  esac
}

# the user namespace every command below runs in: root is the caller, 1… are the caller's subordinate ids
in_ns() { unshare --map-root-user --map-auto --mount --pid --fork --kill-child "$@"; }

tree_lock() { # held until this process exits
  local fd; mkdir -p "$DIR"; exec {fd}>"$DIR/.$1.lock"; flock "$fd"
}

cmd_fetch() {
  local d="$1" url sums top tree="$DIR/$1" dl="$DIR/.downloads" f want got
  # one setup per tree at a time (two test suites may want the same one): a second waits, then finds it made
  tree_lock "$d"
  [ -e "$tree/$READY" ] && { echo "rootfs: $d is at $tree"; return 0; }
  [ ! -e "$tree" ] || cmd_rm "$d"   # an unpack or setup that didn't finish
  read -r url sums top < <(source_of "$d")
  mkdir -p "$dl"; f="$dl/${url##*/}"
  want="$(curl -fsSL "$sums" | awk -v n="${url##*/}" '{ sub(/^\*/, "", $2) } $2 == n { print $1 }')"
  [ -n "$want" ] || die "$sums names no ${url##*/}"
  # a kept download of a "latest" the distro has replaced since doesn't match the list: fetched again, once
  if [ -s "$f" ] && [ "$(sha256sum "$f" | cut -d' ' -f1)" != "$want" ]; then rm -f "$f"; fi
  [ -s "$f" ] || { echo "rootfs: downloading $url"; curl -fL --progress-bar -o "$f.part" "$url"; mv "$f.part" "$f"; }
  got="$(sha256sum "$f" | cut -d' ' -f1)"
  [ "$want" = "$got" ] || { rm -f "$f"; die "$f: sha256 $got, the list says '$want'"; }
  # (a half-unpacked tree's files belong to the namespace's ids: only a removal inside it can delete them)
  [ ! -e "$tree.part" ] || in_ns rm -rf --one-file-system "$tree.part"
  mkdir -p "$tree.part"
  echo "rootfs: unpacking into $tree"
  # unpacked inside the namespace, so each file keeps its owner (apt's _apt, pacman's alpm)
  case "$f" in
    *.zst) in_ns tar --zstd -xpf "$f" -C "$tree.part" --numeric-owner ;;
    *) in_ns tar -xpf "$f" -C "$tree.part" --numeric-owner ;;
  esac
  # (Arch's tarball also holds its package list beside the tree)
  if [ "$top" != . ]; then in_ns bash -c 'mv "$1/$2" "$3" && rm -rf "$1"' _ "$tree.part" "$top" "$tree"; else mv "$tree.part" "$tree"; fi
  case "$d" in
    arch)
      # pacman checks free space against mounts the chroot doesn't have, and needs a mirror and its keys
      in_ns bash -c 'sed -i "s/^CheckSpace/#CheckSpace/" "$1/etc/pacman.conf"
                     echo "Server = https://geo.mirror.pkgbuild.com/\$repo/os/\$arch" > "$1/etc/pacman.d/mirrorlist"' _ "$tree"
      SETTING_UP=1 cmd_run arch -- bash -c 'pacman-key --init >/dev/null && pacman-key --populate archlinux >/dev/null' ;;
    ubuntu-*)
      # no man pages or docs in a build tree; apt's sandbox user exists in the image
      in_ns bash -c 'printf "path-exclude=/usr/share/doc/*\npath-exclude=/usr/share/man/*\npath-exclude=/usr/share/locale/*\n" > "$1/etc/dpkg/dpkg.cfg.d/01-nodoc"' _ "$tree" ;;
  esac
  in_ns touch "$tree/$READY"   # (as root inside: Arch's / is mode 555)
  echo "rootfs: $d is at $tree"
}

cmd_clone() {
  [ -e "$DIR/$1/$READY" ] || cmd_fetch "$1"
  tree_lock "$2"
  [ ! -e "$DIR/$2" ] || die "$DIR/$2 exists"
  [ ! -e "$DIR/$2.part" ] || in_ns rm -rf --one-file-system "$DIR/$2.part"   # a copy that didn't finish
  in_ns cp -a "$DIR/$1" "$DIR/$2.part"
  mv "$DIR/$2.part" "$DIR/$2"
}

cmd_rm() {
  case "$1" in ""|*/*|.|..) die "rm: not a tree name: '$1'" ;; esac
  [ -e "$DIR/$1" ] || return 0
  in_ns rm -rf --one-file-system "$DIR/$1"
}

cmd_run() {
  local binds=() net=() name
  while [ $# -gt 0 ]; do
    case "$1" in
      --bind|--ro-bind) [ $# -ge 2 ] || die "$1 needs HOST:GUEST"; binds+=("$1" "$2"); shift 2 ;;
      --no-net) net=(--net); shift ;;
      --) die "run: no tree named" ;;
      -*) die "run: unknown option '$1'" ;;
      *) name="$1"; shift; break ;;
    esac
  done
  [ "${1:-}" = -- ] || die "run: expected -- before the command"; shift
  [ $# -gt 0 ] || die "run: no command"
  [ -e "$DIR/$name/$READY" ] || [ -n "${SETTING_UP:-}" ] || die "no tree $DIR/$name (rootfs.sh fetch / clone)"
  in_ns "${net[@]}" bash "$ROOT/scripts/rootfs.sh" __enter "$DIR/$name" "${binds[@]}" -- "$@"
}

# inside the namespaces: mount what a distro expects, the binds, then become CMD in the chroot
cmd_enter() {
  local t="$1"; shift
  mount --make-rprivate /
  mount --rbind /dev "$t/dev"
  mount -t proc proc "$t/proc"
  mount --rbind /sys "$t/sys"
  mount -t tmpfs -o mode=1777 tmpfs "$t/tmp"
  mount -t tmpfs -o mode=755 tmpfs "$t/run"
  while [ "$1" != -- ]; do
    local host="${2%%:*}" guest="${2#*:}"
    [ -e "$host" ] || die "bind: no $host"
    if [ -d "$host" ]; then mkdir -p "$t$guest"; else mkdir -p "$(dirname "$t$guest")"; : >>"$t$guest"; fi
    mount --rbind "$host" "$t$guest"
    if [ "$1" = --ro-bind ]; then
      # every mount under it too (a remount touches one); the flags the host locked on a mount stay as they are, or the
      # kernel refuses the remount in a user namespace
      findmnt -Rrno TARGET,VFS-OPTIONS "$t$guest" | while read -r m o; do
        m="$(printf '%b' "$m")"   # (raw output writes a space in a path as \x20)
        f=ro; for x in nosuid nodev noexec noatime nodiratime; do [[ ",$o," != *",$x,"* ]] || f+=",$x"; done
        mount -o "remount,bind,$f" "$m"
      done
    fi
    shift 2
  done
  shift
  ip link set lo up 2>/dev/null || true
  # the host's resolver list as it is now: a kept tree outlives the network it was made on, and a package's own
  # resolv.conf may link into /run. A loopback stub stays: a networked run shares the host's network. Renamed into place,
  # as another run may be reading it. Guard: scripts/test-appimage.sh
  cat "${LIASCAPE_RESOLV_CONF:-/etc/resolv.conf}" > "$t/etc/.resolv.$$"
  mv -fT "$t/etc/.resolv.$$" "$t/etc/resolv.conf"
  exec chroot "$t" /usr/bin/env -i HOME=/root TERM="${TERM:-dumb}" LANG=C.UTF-8 \
    PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin "$@"
}

case "${1:-}" in
  fetch) [ $# = 2 ] || usage 2; cmd_fetch "$2" ;;
  clone) [ $# = 3 ] || usage 2; cmd_clone "$2" "$3" ;;
  run) shift; cmd_run "$@" ;;
  rm) [ $# = 2 ] || usage 2; cmd_rm "$2" ;;
  path) [ $# = 2 ] || usage 2; echo "$DIR/$2" ;;
  __enter) shift; cmd_enter "$@" ;;
  -h|--help) usage 0 ;;
  *) usage 2 ;;
esac
