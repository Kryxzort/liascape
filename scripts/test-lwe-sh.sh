#!/usr/bin/env bash
# Hermetic test of `scripts/lwe.sh --nix`: the re-exec inside `nix develop` keeps the caller's LIASCAPE_LWE_CORE_DIR
# (the devShell sets it to the read-only store core, where `build` could never install). A stub `nix` on PATH mimics
# `nix develop <dir> -c cmd…` by setting the variable to a fake store path, so no nix, build or network is involved.
# `check` is the probe: with no core it dies naming the directory it looked in. Cases:
#   caller's dir:    LIASCAPE_LWE_CORE_DIR=<dir>  → the subcommand looks in <dir>, not the store core
#   unset:           no variable                   → the devShell's store core, as before (build/lwe-core may not exist)
#   explicit store:  the caller names the store core → it looks there (check / test of the store core still work)
#   in a devShell:   LWE_IN_NIX_DEVELOP already set  → no re-exec (the stub nix is never run), the shell's own value stands, its own dir
# The script runs from a copy with its own PIN, so a build/lwe-core in the checkout can't change the outcome.
# Usage: bash scripts/test-lwe-sh.sh   Last line `RESULT pass=N fail=M`.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
T=$(mktemp -d /tmp/liascape-lwesh-XXXXXX)
trap 'rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" /tmp/liascape-lwesh- "$rc"' EXIT INT TERM HUP
REPO="$T/repo"
mkdir -p "$REPO/scripts" "$REPO/third_party/lwe" "$T/bin"
cp "$ROOT/scripts/lwe.sh" "$REPO/scripts/"
cp "$ROOT/third_party/lwe/PIN" "$REPO/third_party/lwe/"
STORE=/nix/store/stub-lwe-core
cat >"$T/bin/nix" <<STUB
#!/usr/bin/env bash
# nix develop <dir> -c cmd… : run cmd with the devShell's variable set
[ "\$1" = develop ] || exit 64
shift 2
[ "\$1" = -c ] || exit 64
echo "\$*" >> "$T/nix.calls"
shift
LIASCAPE_LWE_CORE_DIR=$STORE exec "\$@"
STUB
chmod +x "$T/bin/nix"
pass=0
fail=0
check() { # check <name> ok|bad [why]
  if [ "$2" = ok ]; then pass=$((pass + 1)); echo "PASS $1"; else fail=$((fail + 1)); echo "FAIL $1 — $3"; fi
}
# run_lwe <name> <expected core dir> [env assignments…] — `lwe.sh --nix check` on a core-less dir names the dir it checked;
# NIX_CALLED=yes (default) / no: whether the stub `nix` must have been run (a shell already in the devShell never re-execs)
run_lwe() {
  local name=$1 want=$2 out called=no
  shift 2
  rm -f "$T/nix.calls"
  out=$(env -u LIASCAPE_LWE_CORE_DIR -u LWE_IN_NIX_DEVELOP PATH="$T/bin:$PATH" "$@" bash "$REPO/scripts/lwe.sh" --nix check 2>&1)
  [ -e "$T/nix.calls" ] && called=yes
  case "$out" in
    *"no core at $want/lib/"*)
      if [ "$called" = "${NIX_CALLED:-yes}" ]; then check "$name" ok
      else check "$name" bad "nix called: $called, wanted ${NIX_CALLED:-yes}"; fi ;;
    *) check "$name" bad "wanted a look in $want, got: $(printf '%s' "$out" | tail -2 | tr '\n' ' ')" ;;
  esac
}
run_lwe "caller's dir" "$T/mine" LIASCAPE_LWE_CORE_DIR="$T/mine"
run_lwe "unset" "$STORE"
run_lwe "explicit store" "$STORE" LIASCAPE_LWE_CORE_DIR="$STORE"
NIX_CALLED=no run_lwe "in a devShell" "$T/shell" LWE_IN_NIX_DEVELOP=1 LIASCAPE_LWE_CORE_DIR="$T/shell"
echo "RESULT pass=$pass fail=$fail"
[ "$fail" = 0 ]
