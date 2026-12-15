# Looping: a video as a list of its own passes

Covers `src/player/src/sources/passes.rs` and how `src/player/src/sources/mpv.rs` uses it. Rules:
`.claude/rules/player/sources.md` § Looping. The rest of the mpv source: [sources.md](sources.md).

## Why not mpv's `loop-file`

`loop-file` seeks back only once the picture is over. By then mpv's audio decoder has been at its end for ~0.2 s
and the pull AO has run dry: every wrap was exact silence of one or two graph quanta (two at quantum 1024: 2048
samples; one at 64: 64 samples) with the first picture held as long. Lifting libmpv's "wait for old audio to play"
block changed nothing; a libmpv that decodes ahead across a seek would be a patch other distributions' libmpv
doesn't carry.

An EDL timeline is ordinary playback across a wrap: mpv decodes the next segment's head while the last one's tail
plays. It desynced A/V only where a segment's length wasn't the file's real length: the header's duration leaves out
a late-starting stream and counts codec padding, and mpv's picture follows the sound, so each wrap moved the picture
by the difference.

## The list

`measure` asks ffprobe for the last GOP's packets (`-read_intervals 9999999%`: median 27 ms, 225 ms at worst over
219 wallpapers; past `MEASURE_MAX` the file plays plain). A pass is the longer of picture and sound, rounded up on the
picture's own grid of stamps (refined to ≤ 1 ms where the stream's is coarser, as mpv's `mp_get_codec_timebase`
does), so every frame of every pass stays on that grid. Each pass starts `LEAD` (20 µs) before its first frame:
mpv drops a frame stamped before its segment, and the summed lengths round to either side of it. With no lead, 77 of
300 passes of a 60 fps Matroska clip and 109 of a 23.976 fps MP4 lost their first frame (none of a 30 fps one). The
very first segment starts on the frames (the top list's first entry is `LEAD` shorter), so time 0 is the first frame.

Three nested lists of 128 entries each (`PER_LEVEL`, `LEVELS`) live in memory files (`memfd`, opened by mpv as
`/proc/self/fd/N`): 2,097,152 passes, 58 h of a 0.1 s clip; `loop-file=inf` on the top list is the backstop.
`locate`/`at` map list time to (pass, position) and back: `time_pos` and `duration` read the pass's, a seek
lands in the current pass. A load waits for its measurement on a `lia-measure` thread (the async open measures
while `prepare_core` runs and, once its core is made, waits at most `MEASURE_MAX` for it, so a switch's B rarely
waits and a stalled file never holds an open worker); answers are cached by path and version (device, inode, size,
modification and change time), and a probe that didn't answer or failed isn't, nor one whose file was replaced
meanwhile (that load plays plain): the next load asks again. Every load
measures on that thread, a cached file too: even a `stat` can hang on a stalled mount. At most `MEASURING_MAX` (16)
measure at once: past that a load plays plain, so a rotation through a stalled library never piles up threads.
A load waits for its answer no longer than `MEASURE_WAIT` (`measure_within`): past it the file plays plain and the
late answer is only cached. During a live `path` change the old file plays on until the answer's `loadfile`
replaces it, as a plain load's does: a path change is silent from the moment the old file goes quiet until the new
file's first sound (40–100 ms on a plain load, mostly mpv starting its decoders), so any time the old file spends
quiet before the `loadfile` lengthens it. A cached measurement answers in 1–4 ms, a first one in 10–35 ms; one still
out after `SILENCE_AFTER` (20 ms) mutes the old file (`file-local-options/mute`), so its sound never runs on under its
held picture for longer. Never a `stop`: it silences the file for the whole measurement, and when the file has ended
before the answer (10–35 ms) mpv goes idle, closing its audio output, and the new file waits for a new PipeWire
stream too. The measurement opens the file and keeps the
descriptor (`Measured`); the list names the file through it (`/proc/self/fd/N`), so a file moved over the path
after its measurement can't play under the measured file's pass lengths: the list plays the file measured.
That descriptor lives as long as the list: a file deleted or moved to the trash while it plays keeps its space on
disk until the source's `path` changes (or the source goes), as mpv's own open file would.

## Sound and picture across a wrap

- Sound that ends less than a frame before the pass's end plays back to back with the next pass (mpv relabels
  the sound and the picture follows it): the pass's last frame shows that much shorter. More than a frame is the
  file's own silence: `FILL_AF` (aresample `async=1`, `min_hard_comp` 2 ms) inserts exactly the gap at each wrap.
  Not for less: a pass is up to 1 ms longer than its sound and Matroska's 1 ms stamps read a 4 s PCM track 1 ms
  short; the filter holds back gaps under 2 ms until they add up, then inserts them all — a 112-sample hole every
  other wrap.
- Sound longer than the picture: the pass is the sound's; the last frame holds for the difference, as the file
  plays once.
- AAC in MP4: mpv skips the encoder's priming twice when the edit list covers it (20–45 ms cut off every pass's
  head): the edit list drops it, then the decoder skips `initial_padding` of it once more. FFmpeg 9.0 sets that field
  for such a file; 8.1 and 6.1 leave it 0, and nothing is skipped twice. A file with one edit (ffmpeg warns of more,
  read that way) whose tail reads the same with `advanced_editlist=0` is loaded that way (`Pass::simple_edits`, per
  load through `demuxer-lavf-o`).

## Loop off, end, seek

`loop` maps to mpv's `end` at the current pass's end (`end_of`, half a `LEAD` before the next pass) — `end` is
read per frame, so it applies live. mpv has the next pass's head sound queued from `audio-buffer` plus the device's
buffer before that end: a loop turned off live ends with the pass `QUEUED_AHEAD` (0.5 s × speed) later reaches —
one pass later in a pass's last half second, more on a clip shorter than that — never with a head heard after the
last frame. The passes after the one shown are `extra_passes`, counted down as each shows: the recipe's
`align: end` counts them ([transitions.md](transitions.md) § Align). A file with no sound (or `no_audio` on)
has nothing queued and ends with its pass however late: a short silent loop would otherwise always play one more. A
loop already off keeps its end when `false` comes again, muted meanwhile too; only a seek (nothing queued) moves it to
the pass the seek lands in.

While a pass's last frame shows and another pass follows, `time_pos` reads 0, as mpv's own loop reported it: the
transition recipe counts a shared looping A's boundary one frame after that drop. It comes off the same position and
end as `extra_passes`, so a loop turned off there (a silent clip's, with its own pass) reads the last frame's own time
again.

## Where it doesn't apply

Stepped mode, stills (`vf_still`), images, URLs and a file ffprobe can't read (or a missing ffprobe) play plain,
with `loop-file` and its gap. So do formats without a reliable tail (`gif`, `apng`, `image2`, `webp`, `*_pipe`)
and passes under 0.1 s.

## Measured (quantum 1024 and 64, 30 and 60 fps, PCM in Matroska and AAC in MP4)

No exact silence across the wraps, the recording contiguous sample for sample over each wrap, heads intact at
every wrap. Sound recorded minus picture read from the source's texture: −11 ms at 1024 and −30 ms at 64 at 30 fps,
steady from the first second. The texture changes about a frame before mpv's target time; what the screen shows
against what the speaker plays isn't measured (`docs/TODO.md`).
