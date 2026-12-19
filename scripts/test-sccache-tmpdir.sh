#!/usr/bin/env bash
# The dev shell's compile cache outlives the TMPDIR of whoever started it: an sccache server keeps the TMPDIR of the
# rustc call that started it, and a test run (scripts/test-player.sh: TMPDIR in its own temp folder) or a plain
# `nix develop -c cargo …` (TMPDIR a nix-shell.* folder) deletes that folder while the shared server lives on, so every
# Rust build on the machine then fails "sccache: Failed to create temp dir …: No such file or directory". The flake's
# RUSTC_WRAPPER (flake.nix, liascape-sccache) gives sccache a stable temp folder instead.
#   bash scripts/test-sccache-tmpdir.sh        Summary line: SCCACHE-TMPDIR ok | SCCACHE-TMPDIR FAILED …
# Hermetic: a private SCCACHE_DIR and server socket (SCCACHE_SERVER_UDS), so the shared server is never reached, started or
# stopped; the private server is stopped at the end. No network (a crate with no dependencies, --offline).
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
if [ "${1:-}" != --inside ]; then
  exec env -u LD_LIBRARY_PATH nix develop "$ROOT" -c bash "$ROOT/scripts/test-sccache-tmpdir.sh" --inside
fi
. "$ROOT/scripts/test-tmp.sh"
T=$(lp_tmp_make liascape-sct)
export SCCACHE_DIR=$T/cache SCCACHE_SERVER_UDS=$T/s.sock SCCACHE_IDLE_TIMEOUT=60 SCCACHE_ERROR_LOG=$T/server.log
unset SCCACHE_SERVER_PORT
cleanup() { rc=$?; trap - EXIT INT TERM HUP; sccache --stop-server >/dev/null 2>&1; lp_tmp_done "$T" liascape-sct- "$rc"; }
trap cleanup EXIT INT TERM HUP
fail() { echo "SCCACHE-TMPDIR FAILED: $*"; [ -s "$T/server.log" ] && tail -5 "$T/server.log"; exit 1; }

[ -n "${RUSTC_WRAPPER:-}" ] || fail "the dev shell sets no RUSTC_WRAPPER"
mkdir -p "$T/gone" "$T/crate/src"
printf '[package]\nname = "sct"\nversion = "0.1.0"\nedition = "2021"\n' > "$T/crate/Cargo.toml"
echo 'pub fn one() -> u32 { 1 }' > "$T/crate/src/lib.rs"
build() { CARGO_INCREMENTAL=0 cargo build --offline --quiet --manifest-path "$T/crate/Cargo.toml" --target-dir "$T/target" > "$T/$1.log" 2>&1; }
# the first build starts the server, under a TMPDIR that is deleted right after (a finished test run's)
TMPDIR=$T/gone build first || { tail -5 "$T/first.log"; fail "the first build failed"; }
[ -S "$SCCACHE_SERVER_UDS" ] || fail "the first build started no private server: proved nothing"
rm -rf "$T/gone"
# a changed source (a cache miss: the server needs its temp folder) from a caller whose TMPDIR is alive
echo 'pub fn two() -> u32 { 2 }' > "$T/crate/src/lib.rs"
TMPDIR=$T build second || { tail -3 "$T/second.log"; fail "a build after the starter's TMPDIR was deleted failed"; }
sccache --show-stats > "$T/stats.log" 2>&1; misses=$(awk '/^Cache misses /{print $3; exit}' "$T/stats.log")
[ "${misses:-0}" -ge 2 ] || fail "the server compiled ${misses:-0} of the 2 builds itself: proved nothing"
echo "SCCACHE-TMPDIR ok"
