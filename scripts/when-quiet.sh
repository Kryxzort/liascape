#!/usr/bin/env bash
# Run one of the player's timing tests once the machine is quiet: nextest's run-wrapper for the tests that judge wall-clock
# pacing (src/player/.config/nextest.toml lists them). On a busy machine they fail for the machine, so each waits until
# fewer than LIASCAPE_QUIET_BUSY cores are busy (measured over a LIASCAPE_QUIET_WINDOW-second look at /proc/stat, not the
# 1-minute load average) and the drive holding / is busy less than LIASCAPE_QUIET_DISK_BUSY % of that look (its io_ticks
# in /proc/diskstats), at most LIASCAPE_QUIET_WAIT seconds. Still busy then:
#  - under scripts/test-player.sh (LIASCAPE_LOAD_SKIPS=<file>) the test is skipped for load and recorded there; that run says
#    so in its summary and isn't a pass. A test whose first try failed is never skipped on its retry: it fails.
#  - under a bare `cargo nextest run`, which would report a skip as a pass, it runs anyway.
# Others starting work during the run (a build, a player, a decoder in another suite) breaks it as surely, so a run is also
# measured: the cores busy over its whole length minus what its own processes used, and the disk's share. A test that
# FAILED while either was at or above its quiet bound is recorded as skipped for load (same file, same summary), never as a failure: its timing proves
# nothing. One that passed passed.
#   bash scripts/when-quiet.sh <test binary> <args…>
#   LIASCAPE_PROC_STAT=<file>: instead of /proc/stat (tests)    LIASCAPE_QUIET_BUSY=<cores>    LIASCAPE_QUIET_WINDOW=<s>
#   LIASCAPE_QUIET_CORES=<n>: the machine's core count (tests, with LIASCAPE_PROC_STAT)
#   LIASCAPE_PROC_DISKSTATS=<file>: instead of /proc/diskstats (tests)    LIASCAPE_QUIET_DISK=<name>: the drive (tests)
#   LIASCAPE_QUIET_DISK_BUSY=<percent>
# The wait is well under nextest's slow-timeout (300 s), which counts it.      Guard: scripts/test-when-quiet.sh
# Measured on 24 cores, one run per cell, the four tests under load generators of ours with nothing else running:
#   nothing: all pass (also at a stale 1-minute load of 20-38 left by a burner that had just stopped: the load average lags)
#   a 4K GPU shader at 100 % GPU utilisation, 1 core: all pass          memory pressure (PSI): never above 0.1 s over a run
#   6 threads copying 256 MB buffers (memory bandwidth, 6 of 24 cores busy): align_end and crash_never fail, 4 of 5 runs
#   24 threads of sha256 (cores saturated, little memory traffic): the tone test fails in 3 of 3, align_end 2 of 3
#   a_fast_speed_… passed in every cell. So what breaks them is other work's CPU and memory-bandwidth use, never the GPU or
#   memory pressure; the load average is that, late and averaged.
# The bound, from a second series: the three other tests beside N threads of one kind, one process each at normal
# priority, beside a desktop that kept 1.3-2.5 cores busy itself; failed runs of runs:
#   cpuN (sha256sum /dev/zero): 2, 3, 4, 5 threads 0 of 5 each; 8, 12, 24 threads 0 of 3 each
#   memN (a 256 MB buffer copy, ~38 GB/s each): 2, 3, 5 threads 0 of 5; 4 threads the tone test 1 of 5 (two bus cycles,
#   once); 6 threads 0 of 8; 7 threads 0 of 3; 8 threads align_end 3 of 3; 12 threads align_end and crash_never 3 of 3
# handoff_no_seam (B's frame marker per tick, 1 ± 1 frames a 30 fps interval): 0 of 31 failed alone, 0 of 20 beside 8 memory
# threads, 16 of 20 beside 16, 10 of 20 beside 24 (0 of 40 beside 12 / 24 sha256 threads). The jumps (up to 7 frames in 3-10 ms of
# wall time) fell in every phase of the effect (2 of 26 failed runs first broke at the handoff): B's texture is read late on a starved box, never a seam.
# a_fast_speed_… (2× with the decoder skipping: mpv's VO drops <= 3/s, played 1.8-2.2×, presents >= 45/s, p95 <= 1.6 p50): 0 of 8 failed
# alone, 0 of 6 beside 8 memory threads, 0 of 12 beside 12 / 24 sha256 threads; beside 16 memory threads 6 of 8 failed, beside 24 4 of 6. Skipping held
# in all of them (played 1.97-2.03×, 46-61 presents/s, the slowest present 57 ms, never a held frame): what the load takes is the few VO drops
# a second (1.3-3.3/s in a quarter of the windows, once 15.8/s) and p95 up to 2.3× p50, never the pacing.
# crash_never_touches_other_outputs, with and without the kills (the same windows, the kill left out), failed runs of runs:
#   alone 0 of 10 / 0 of 10; 24 sha256 threads 0 of 10 / 0 of 10; 4 memory threads 1 of 15 / 0 of 15; 8 threads 4 of 30 / 1 of 30;
#   16 threads 9 of 10 / 10 of 10; 24 threads 10 of 10 / 10 of 10. From 16 threads on, the frames VIRTUAL-1 held (60-99 ms against
#   a 33 ms frame, fps down to 28) are the same with no kill, so load alone does it, never a kill touching the other output.
#   Measured while a restart still spawned its worker on the loop (it starts on lia-worker-spawn now), the kill's own cost was
#   the loop's longest tick: +1-1.5 ms (median 3.4 against 2.2 beside 8 threads, 1.4 against 1.15 alone), so the 5 ms bound
#   is what all 5 kill failures up to 8 threads broke (5.1-15.5 ms; the frames held).
# Failures start at 6 memory threads in the first series and 8 in the second, which the gate reads as ~8 and ~10 cores
# busy with the desktop's own; a quarter of the cores (6 of 24) holds back at 4 such threads beside that desktop, two
# below the first failure. What runs out is memory bandwidth, not cores, so elsewhere the quarter is a proportion, not a
# measurement.
# Disk IO, partial (docs/TODO.md has the rest): N writers of 512 MB files (O_DIRECT, random data) on /'s drive, beside a
# desktop keeping ~7 cores busy itself; iowait counts as idle, so the cores showed only the writers' own CPU:
#   ioN: 2 writers (1.4 GB/s; gate 9.2 busy, 1.0 iowait): align_end passed 1 of 1, then the drive went 74 → 84 °C in
#   16 s and the series stopped. 3, 4, 5 writers unmeasured: at full speed the drive overheats before a run ends.
# So the gate reads the disk itself: the share of the look the drive holding / had IO in flight (io_ticks; for a partition,
# its whole drive, which also covers a filesystem over two partitions of it). Not iowait: the kernel books it only on a
# CPU that is idle with a task blocked on IO, so on many cores a few blocked writers are a sliver of the total, a writer
# whose writes go through the page cache never blocks, and one that blocks moves between CPUs. The bound, 50 %: an idle
# desktop reads 0-11 % on the drive measured (io_ticks rounds a jiffy with any IO up to a whole one), one writer at full
# speed ~100 %; with what IO does to the tests unmeasured (above), half holds back sustained writes (a copy, a build, a
# download) and not a desktop's flushes.
# the cores the "cpu " line of /proc/stat sums: every online one, not nproc's (it counts only those this process may use)
n=${LIASCAPE_QUIET_CORES:-$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 8)}
max=${LIASCAPE_QUIET_BUSY:-$(( n / 4 > 2 ? n / 4 : 2 ))} wait=${LIASCAPE_QUIET_WAIT:-120} win=${LIASCAPE_QUIET_WINDOW:-2}
dmax=${LIASCAPE_QUIET_DISK_BUSY:-50} hz=$(getconf CLK_TCK 2>/dev/null || echo 100)
test="${NEXTEST_BINARY_ID:-?} ${NEXTEST_TEST_NAME:-?}"
stat_file=${LIASCAPE_PROC_STAT:-/proc/stat} disk_file=${LIASCAPE_PROC_DISKSTATS:-/proc/diskstats}
if [ -n "${LIASCAPE_QUIET_DISK+x}" ]; then disk=$LIASCAPE_QUIET_DISK
else
  src=$(findmnt -no SOURCE / 2>/dev/null); src=${src%%\[*}   # btrfs adds [/subvolume]
  disk=$(basename "$(readlink -f "$src" 2>/dev/null)")
  [ -e "/sys/class/block/$disk/partition" ] && disk=$(basename "$(readlink -f "/sys/class/block/$disk/..")")
fi
# busy and total jiffies of all cores (iowait counts as idle), the disk's busy ms (0 for one not found: it holds nothing)
sample() { awk '/^cpu / { b = $2 + $3 + $4 + $7 + $8 + $9; print b, b + $5 + $6; exit }' "$stat_file"
  awk -v d="$disk" '$3 == d { io = $13 } END { print io + 0 }' "$disk_file" 2>/dev/null || echo 0; }
read2() { { read -r "$1" "$2"; read -r "$3"; } < <(sample); }
# cores busy and the disk's busy percentage between two samples, the cores less own CPU seconds:
# <busy0> <total0> <io0> <busy1> <total1> <io1> [own]; the elapsed time is the cores' own clock (total jiffies / n)
cores() { awk -v n="$n" -v own="${7:-0}" -v hz="$hz" -v b0="$1" -v t0="$2" -v i0="$3" -v b1="$4" -v t1="$5" -v i1="$6" \
  'BEGIN { c = t1 > t0 ? n * ((b1 - b0) - own * hz) / (t1 - t0) : 0; d = t1 > t0 ? 100 * (i1 - i0) * hz * n / (1000 * (t1 - t0)) : 0
    printf "%.1f cores busy, disk %d %%", (c < 0 ? 0 : c), (d < 0 ? 0 : (d > 100 ? 100 : d)) }'; }
look() { read2 b0 t0 i0; sleep "$win"; read2 b1 t1 i1; cores "$b0" "$t0" "$i0" "$b1" "$t1" "$i1"; }
over() { awk -v c="${1%% *}" -v d="$(sed 's/.*disk \([0-9]*\) %.*/\1/' <<<"$1")" -v m="$max" -v dm="$dmax" 'BEGIN { exit !(c >= m || d >= dm) }'; }
bound="quiet is below $max cores and $dmax % disk"
while busy=$(look); over "$busy"; do
  if [ "$SECONDS" -lt "$wait" ]; then continue; fi
  if [ "${NEXTEST_ATTEMPT:-1}" -gt 1 ]; then
    echo "when-quiet: it failed, and the machine ($busy; $bound) is too busy to run it again" >&2; exit 1
  elif [ -n "${LIASCAPE_LOAD_SKIPS:-}" ]; then
    printf '%s\t%s after %s s\n' "$test" "$busy" "$SECONDS" >> "$LIASCAPE_LOAD_SKIPS" && exit 0
    echo "when-quiet: the machine is busy and the skip couldn't be recorded in $LIASCAPE_LOAD_SKIPS" >&2; exit 1
  fi
  echo "when-quiet: the machine is busy ($busy; $bound) after $SECONDS s: running anyway, its timing proves nothing" >&2; break
done
read2 rb0 rt0 ri0; t_start=$SECONDS
"$@"; rc=$?
[ "$rc" = 0 ] && exit 0
# failed: was it the machine? cores busy over the run, less this run's own processes' CPU (the children it waited for)
read2 rb1 rt1 ri1
# `times` in this shell: in a $(…) subshell it reads the subshell's own, always 0
tf=$(mktemp); times > "$tf"
own=$(tail -n 1 "$tf" | awk '{ for (i = 1; i <= 2; i++) { split($i, a, /[ms]/); s += a[1] * 60 + a[2] } print s }'); rm -f "$tf"
others=$(cores "$rb0" "$rt0" "$ri0" "$rb1" "$rt1" "$ri1" "$own")
# a retry's failure is a failure, whatever the machine did: its first try failed too
if over "$others" && [ -n "${LIASCAPE_LOAD_SKIPS:-}" ] && [ "${NEXTEST_ATTEMPT:-1}" -le 1 ]; then
  printf '%s\tfailed while others used %s over its %s s (%s)\n' "$test" "${others/ busy/}" "$((SECONDS - t_start))" "$bound" >> "$LIASCAPE_LOAD_SKIPS" && exit 0
fi
exit "$rc"
