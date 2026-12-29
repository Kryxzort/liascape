//! A video plays as one long list of its own passes ([`PassList`], mpv's EDL timeline), so a loop wrap is ordinary
//! playback: mpv decodes the next pass's head while the last one's tail plays. mpv's own `loop-file` can't — it seeks
//! only once the picture is over, when the sound device has been out of data for its whole latency (one or two graph
//! quanta of silence, and a first picture held that long). Walkthrough and measurements:
//! `docs/player/modules/looping.md`.
//!
//! The list needs each pass's exact length, which a file's header doesn't say (it leaves out a late-starting stream,
//! counts codec padding): [`measure`] asks ffprobe for the last packets. A file it can't measure plays plain.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::process::{Command, Stdio};
use std::sync::{LazyLock, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;

use super::ahead::Picture;

/// How long ffprobe may take (measured 10–30 ms; 0.2 s for a file that is one long GOP, whose tail is the whole
/// file). Past it the file plays plain.
pub const MEASURE_MAX: Duration = Duration::from_secs(2);

/// Passes shorter than this play plain: a still in a video container, whose wrap nobody sees or hears.
const MIN_LEN: f64 = 0.1;

/// How far a pass starts before its first frame. mpv drops a frame that is stamped before its segment, and the sum of
/// the lengths before a pass rounds to either side of its first frame's stamp: with the two equal, 77 of 300 passes of
/// a 60 fps Matroska clip and 109 of a 23.976 fps MP4 lost that frame (a clip whose stamps are round loses none).
/// Guard: `tests/sources.rs` `every_pass_decodes_every_frame`.
const LEAD: f64 = 20e-6;

/// Passes per list, and lists of lists: 2 million passes (58 h of the shortest, 24 days of 1 s) from three short
/// lists. The last level is mpv's `loop-file`, gap and all.
const PER_LEVEL: u64 = 128;
const LEVELS: u32 = 3;

/// Inserts silence where the sound's time stamps leave a gap. mpv plays the samples on either side of one back to
/// back and the picture follows the sound, so a clip whose sound ends a second before its picture would drop that
/// second of pictures at every wrap. Only for a pass whose sound leaves more than a frame open ([`fills`]): a pass
/// is a whole number of steps of the picture's grid (up to 1 ms past the sound) and container stamps are only that
/// exact (Matroska: 1 ms), and this filter holds back a gap under its 2 ms until gaps add up past it — a hole every
/// other wrap. Guard: `a_pass_fills_only_a_frame_or_more_of_missing_sound`.
pub const FILL_AF: &str = "@liascape-fill:lavfi=[aresample=async=1:min_hard_comp=0.002]";

/// One pass of a file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pass {
    /// Seconds from one pass's first frame to the next one's: never less than the file's own picture and sound.
    pub len: f64,
    /// The file's own time of its first frame or sample (0 in most; an MPEG-TS starts anywhere, some files below 0).
    pub start: f64,
    /// More than a frame of the pass has no sound: [`FILL_AF`].
    pub fill: bool,
    /// Read the file without ffmpeg's `advanced_editlist`: mpv skips the encoder's priming samples twice in an
    /// MP4 that has an edit for them (20–45 ms off the head of the sound), and this file has the same time stamps
    /// either way. Guard: `tests/api.rs` `a_looping_videos_sound_has_no_gap_and_stays_in_sync` (AAC in MP4).
    pub simple_edits: bool,
    /// What its frames decoded ahead of a wrap are ([`super::ahead`]).
    pub picture: Picture,
}

/// A version of a file: its device and inode (another file moved over it), size, and modification and change times
/// (a rewrite that put its modification time back still changes the change time).
type Version = (u64, u64, u64, SystemTime, i64, i64);

/// [`measure`]'s answers by path, with the version measured.
type Cache = HashMap<String, (Version, Option<Pass>)>;
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Mutex::default);
/// Entries past this are dropped, all at once: a rotation through a whole library keeps no more.
const CACHE_MAX: usize = 512;

/// Paths whose measurement hangs before it looks at the file, as one on a stalled mount hangs in its `stat`: a stand-in
/// for the tests, which can't stall a real mount ([`hold_measuring`]).
static HELD: (Mutex<Vec<String>>, std::sync::Condvar) = (Mutex::new(Vec::new()), std::sync::Condvar::new());

/// Holds every measurement of `path` before it looks at the file until the returned guard drops: what a file on a
/// stalled mount does, for the tests (`tests/sources.rs` `a_stalled_measurement_plays_the_new_file_plain`).
pub fn hold_measuring(path: &str) -> MeasureHold {
    HELD.0.lock().unwrap_or_else(|e| e.into_inner()).push(path.to_string());
    MeasureHold(path.to_string())
}

/// [`hold_measuring`]'s hold, released on drop.
pub struct MeasureHold(String);

impl Drop for MeasureHold {
    fn drop(&mut self) {
        let mut held = HELD.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = held.iter().position(|p| *p == self.0) {
            held.remove(i);
        }
        HELD.1.notify_all();
    }
}

/// Waits while [`hold_measuring`] holds `path`.
fn wait_while_held(path: &str) {
    let mut held = HELD.0.lock().unwrap_or_else(|e| e.into_inner());
    while held.iter().any(|p| p == path) {
        held = HELD.1.wait(held).unwrap_or_else(|e| e.into_inner());
    }
}

/// What names a version of the file: `None` for anything but a regular file (a URL, a device, a missing one).
/// Guard: `a_replaced_file_is_a_new_version`.
fn version(path: &str) -> Option<Version> {
    version_of(&std::fs::metadata(path).ok()?)
}

fn version_of(m: &std::fs::Metadata) -> Option<Version> {
    use std::os::unix::fs::MetadataExt;
    m.is_file().then_some(())?;
    Some((m.dev(), m.ino(), m.len(), m.modified().ok()?, m.ctime(), m.ctime_nsec()))
}

/// `path` opened, with the version of the file it opened: `None` for anything but a regular file it can read. Never
/// waits on a FIFO or a device (`O_NONBLOCK`, which changes nothing for a regular file).
fn open_version(path: &str) -> Option<(File, Version)> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .ok()?;
    let v = version_of(&file.metadata().ok()?)?;
    Some((file, v))
}

/// A measured file's pass, with the file it was measured on held open: its list names the file through this
/// descriptor ([`PassList::bound`]), so a file moved over the path after the measurement never plays under these
/// lengths (they'd cut it or hold its last picture at every wrap). Guard: `tests/sources.rs`
/// `a_file_swapped_after_its_measurement_keeps_its_own_pass_lengths`.
#[derive(Debug)]
pub struct Measured {
    pub pass: Pass,
    file: File,
}

/// [`measure`]'s earlier answer for this version of `path`: `Some(None)` = plays plain.
fn cached(path: &str, v: &Version) -> Option<Option<Pass>> {
    let c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    c.get(path).filter(|(at, _)| at == v).map(|(_, p)| *p)
}

/// The pass of `path`, from the cache or measured now, with the file measured: blocks for an `open` and as long as
/// ffprobe takes (≤ [`MEASURE_MAX`] each of at most two runs) — never on the loop. `None` = the file plays plain.
pub fn measure(path: &str) -> Option<Measured> {
    measure_with(path, ffprobe)
}

/// [`measure`] with `probe` for ffprobe (`probe(path, simple_edits)`).
fn measure_with(path: &str, probe: impl Fn(&str, bool) -> Option<Probed>) -> Option<Measured> {
    wait_while_held(path);
    let (file, v) = open_version(path)?;
    if let Some(p) = cached(path, &v) {
        return p.map(|pass| Measured { pass, file });
    }
    // Only what a probe answered is kept: one that didn't (a stalled mount, a busy machine) or failed (an I/O error, a
    // file it can't read) is asked again at the next load. Kept, it would leave the file on the gap of plain playback
    // or its double-skipped priming for good. Guard: `an_unanswered_probe_is_asked_again`.
    let (edited, _) = probe(path, false)?;
    let (pass, answered) = match pass_of(&edited) {
        // The last packet's padding decodes too in that reading: the pass's end cuts it off.
        Some(pass) if primed_edit(&edited) => match probe(path, true) {
            Some((simple, warnings)) => {
                let simple_edits = reads_simply(&edited, &simple, &warnings);
                (Some(Pass { simple_edits, ..pass }), true)
            }
            None => (Some(pass), false),
        },
        pass => (pass, true),
    };
    // Replaced meanwhile (moved over, still being written): the answer may be the old file's, and a list of its
    // passes over the new one cuts it or holds its last picture.
    // Guard: `a_file_replaced_while_measured_is_asked_again`.
    if version(path).as_ref() != Some(&v) {
        return None;
    }
    if answered {
        let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if c.len() >= CACHE_MAX {
            c.clear();
        }
        c.insert(path.to_string(), (v, pass));
    }
    pass.map(|pass| Measured { pass, file })
}

/// [`measure`] on a `lia-measure` thread ([`spawn_measuring`]), `done` called with its answer, or with `None` once
/// `within` passes first: the load waiting for it then plays plain, and the late answer is only cached. `late` is
/// called once `late_after` passes without an answer (never with one in time). A file on a stalled mount holds the
/// measurement (and its slot) for as long as the mount stalls, never the load. Guard: `tests/sources.rs`
/// `a_stalled_measurement_plays_the_new_file_plain`.
pub fn measure_within(
    path: &str,
    within: Duration,
    late_after: Duration,
    late: impl FnOnce() + Send + 'static,
    done: impl FnOnce(Option<Measured>) + Send + 'static,
) -> std::io::Result<()> {
    let p = path.to_string();
    spawn_measuring(move || {
        let (tx, rx) = mpsc::channel();
        let measuring = std::thread::Builder::new().name("lia-measure".into()).spawn(move || {
            let _ = tx.send(measure(&p));
        });
        if measuring.is_err() {
            return done(None);
        }
        let first = late_after.min(within);
        let answer = match rx.recv_timeout(first) {
            Err(mpsc::RecvTimeoutError::Timeout) => {
                late();
                rx.recv_timeout(within - first)
            }
            answer => answer,
        };
        match answer {
            Ok(m) => done(m),
            Err(_) => {
                done(None);
                // Counted as running until it ends: a stalled library's measurements stay bounded.
                let _ = rx.recv();
            }
        }
    })
}

/// [`measure`] on a thread of its own ([`spawn_measuring`]), its answer cached: the receiver hears when it is. A
/// caller that waits does so with a bound — a file on a stalled mount can hold the thread for as long as the mount
/// stalls.
pub fn prefetch(path: &str) -> std::io::Result<mpsc::Receiver<()>> {
    let (tx, rx) = mpsc::channel();
    let p = path.to_string();
    spawn_measuring(move || {
        measure(&p);
        let _ = tx.send(());
    })?;
    Ok(rx)
}

/// Measurements running at once, past which a load plays plain: a file on a stalled mount holds its thread (and a
/// source's wake descriptor) as long as the mount stalls, and a rotation that keeps trying it would pile them up.
pub const MEASURING_MAX: usize = 16;
static MEASURING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `job` on a `lia-measure` thread of its own; `WouldBlock` while [`MEASURING_MAX`] others run. Guard:
/// `measurements_in_flight_are_bounded`.
pub fn spawn_measuring(job: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    use std::sync::atomic::Ordering::SeqCst;
    if MEASURING.fetch_add(1, SeqCst) >= MEASURING_MAX {
        MEASURING.fetch_sub(1, SeqCst);
        return Err(std::io::ErrorKind::WouldBlock.into());
    }
    /// Counts the job out however its thread ends (or never starts).
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            MEASURING.fetch_sub(1, SeqCst);
        }
    }
    let done = Done;
    std::thread::Builder::new()
        .name("lia-measure".into())
        .spawn(move || {
            let _done = done;
            job();
        })
        .map(|_| ())
}

/// What one ffprobe run said of a file, and what ffmpeg warned of reading it.
type Probed = (Value, String);

/// The file's streams and its last packets (from the last keyframe on), and what ffmpeg warned of reading it. `None` =
/// no answer within [`MEASURE_MAX`], a failed run, or no ffprobe.
fn ffprobe(path: &str, simple_edits: bool) -> Option<Probed> {
    let mut cmd = Command::new("ffprobe");
    cmd.args(["-v", "warning"]);
    if simple_edits {
        cmd.args(["-advanced_editlist", "0"]);
    }
    cmd.args([
        "-read_intervals",
        "9999999%",
        "-show_entries",
        "format=format_name,start_time:\
         stream=index,codec_type,time_base,start_time,initial_padding,width,height,pix_fmt,avg_frame_rate:\
         stream_disposition=default,attached_pic:\
         packet=stream_index,pts,dts,duration,flags",
        "-of",
        "json",
        "-i",
        path,
    ]);
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
    // Each pipe read on a thread of its own: a probe that hangs is killed, and the killed process's pipes end the
    // threads.
    let read = |mut pipe: Box<dyn Read + Send>| {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut b = Vec::new();
            let _ = tx.send(pipe.read_to_end(&mut b).is_ok().then_some(b));
        });
        rx
    };
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    let (out, err) = (read(Box::new(stdout)), read(Box::new(stderr)));
    let deadline = Instant::now() + MEASURE_MAX;
    let take = |rx: &mpsc::Receiver<Option<Vec<u8>>>| {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok().flatten()
    };
    let got = take(&out).and_then(|b| Some((b, take(&err)?)));
    if got.is_none() {
        let _ = child.kill();
    }
    let ok = child.wait().is_ok_and(|s| s.success());
    let (b, e) = got.filter(|_| ok)?;
    Some((serde_json::from_slice(&b).ok()?, String::from_utf8_lossy(&e).into_owned()))
}

fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str()?.parse().ok())
}

fn float(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.parse().ok())
}

/// A stream of ffprobe's answer, as far as a pass needs it.
struct Track<'a> {
    index: i64,
    /// Seconds per time stamp.
    tick: f64,
    start: f64,
    v: &'a Value,
}

impl Track<'_> {
    /// The packets that are played (an edit list discards the others).
    fn packets<'p>(&self, probe: &'p Value) -> impl Iterator<Item = &'p Value> + use<'p> {
        let index = self.index;
        probe["packets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(move |p| int(&p["stream_index"]) == Some(index))
            .filter(|p| !p["flags"].as_str().unwrap_or("").contains('D'))
    }

    fn stamp(p: &Value) -> Option<i64> {
        int(&p["pts"]).or_else(|| int(&p["dts"]))
    }

    /// Its packets' (stamp, duration) in stamp order.
    fn stamps(&self, probe: &Value) -> Vec<(i64, i64)> {
        let mut s: Vec<(i64, i64)> = self
            .packets(probe)
            .filter_map(|p| Some((Self::stamp(p)?, int(&p["duration"]).unwrap_or(0))))
            .collect();
        s.sort_unstable();
        s
    }

    /// How long the last of `stamps` lasts: its duration, else the step to it from the one before.
    fn last_len(stamps: &[(i64, i64)]) -> Option<i64> {
        let step = stamps.windows(2).last().map(|w| w[1].0 - w[0].0);
        stamps.last().map(|l| l.1).filter(|d| *d > 0).or(step.filter(|s| *s > 0))
    }

    /// When its last packet ends (one without a duration lasting as long as the step to it). Guard:
    /// `a_pass_counts_a_last_packet_without_a_duration`.
    fn end(&self, probe: &Value) -> Option<f64> {
        let s = self.stamps(probe);
        let last = s.last()?.0 + Self::last_len(&s).unwrap_or(0);
        let ends = s.iter().map(|(t, d)| t + d).max()?;
        Some(last.max(ends) as f64 * self.tick)
    }
}

/// The first stream of `kind` mpv would play: the one flagged default, else the first. Cover art isn't a picture.
fn track<'a>(probe: &'a Value, kind: &str) -> Option<Track<'a>> {
    let all: Vec<Track<'a>> = probe["streams"]
        .as_array()?
        .iter()
        .filter(|s| s["codec_type"] == kind && int(&s["disposition"]["attached_pic"]) != Some(1))
        .filter_map(|s| {
            let (n, d) = s["time_base"].as_str()?.split_once('/')?;
            Some(Track {
                index: int(&s["index"])?,
                tick: n.parse::<f64>().ok()? / d.parse::<f64>().ok().filter(|d| *d > 0.0)?,
                start: float(&s["start_time"]).unwrap_or(0.0),
                v: s,
            })
        })
        .collect();
    let default = all
        .iter()
        .position(|t| int(&t.v["disposition"]["default"]) == Some(1))
        .unwrap_or(0);
    all.into_iter().nth(default)
}

/// The pass of a probed file; `None` = it plays plain (no moving picture, or no telling where it ends).
fn pass_of(probe: &Value) -> Option<Pass> {
    let format = probe["format"]["format_name"].as_str()?;
    // Stills and silent animations: nothing to hear, and their durations are guesses.
    if format
        .split(',')
        .any(|f| f.ends_with("_pipe") || matches!(f, "gif" | "apng" | "image2" | "webp"))
    {
        return None;
    }
    let video = track(probe, "video")?;
    // The file's own time, below 0 too: an EDL's `start` is in it (mpv's default for it is this start), so a pass
    // from 0 would cut the head of a file that starts before. Guard: `a_pass_starts_where_the_file_does_even_before_0`.
    let start = float(&probe["format"]["start_time"]).unwrap_or(0.0);
    let picture = video.end(probe)?;
    let sound = track(probe, "audio").and_then(|a| a.end(probe));
    let end = sound.map_or(picture, |s| s.max(picture)) - start;
    // A pass starts on the picture's own grid of stamps: what the decoder rounds to it stays where it was. mpv
    // counts in a finer one where the stream's is coarser than 1 ms (`mp_get_codec_timebase`).
    let grid = video.tick / (video.tick * 1000.0).ceil().max(1.0);
    let len = ((end + LEAD) / grid - 1e-6).ceil() * grid;
    let frame = frame_of(&video, probe);
    (end.is_finite() && len >= MIN_LEN).then(|| Pass {
        len,
        start,
        fill: fills(len, start, frame, probe),
        simple_edits: false,
        picture: Picture::of(video.v),
    })
}

/// Whether the sound leaves more than a frame of a pass open, at its head and tail together (a wrap has both): the
/// file's own silence. Less is played back to back, the pass's last frame shown that much shorter. A file without
/// sound has nothing to fill.
fn fills(len: f64, start: f64, frame: f64, probe: &Value) -> bool {
    track(probe, "audio").is_some_and(|a| {
        let head = (a.start - start).max(0.0);
        // No packet after the last keyframe: the sound ended before it.
        let tail = a.end(probe).map_or(f64::INFINITY, |e| len - (e - start));
        head + tail > frame
    })
}

/// How long the picture's last frame lasts (its packet's duration, else the step to it from the one before; 1/30 s
/// when neither is known).
fn frame_of(video: &Track, probe: &Value) -> f64 {
    Track::last_len(&video.stamps(probe)).map_or(1.0 / 30.0, |t| t as f64 * video.tick)
}

/// The sound starts with an edit-listed encoder delay that mpv skips once more (`Pass::simple_edits`). That second
/// skip is the stream's own `initial_padding` (libavcodec's `delay`, `ad_lavc.c`), so an FFmpeg that leaves it 0 for
/// such a file (8.1; 9.0 sets it) needs nothing.
fn primed_edit(probe: &Value) -> bool {
    let mov = probe["format"]["format_name"]
        .as_str()
        .is_some_and(|f| f.split(',').any(|f| f == "mov" || f == "mp4"));
    mov && track(probe, "audio")
        .and_then(|a| int(&a.v["initial_padding"]))
        .is_some_and(|n| n > 0)
}

/// The simple reading (`simple`, with what ffmpeg `warnings` printed reading it) plays as the `edited` one but for the
/// priming: `Pass::simple_edits`.
fn reads_simply(edited: &Value, simple: &Value, warnings: &str) -> bool {
    // More than one edit (past a leading empty one): the simple reading keeps only the first, and an edit in the
    // middle shows in neither tail. ffmpeg's `mov` demuxer says so whenever it reads such a file that way.
    let several = warnings.contains("multiple edit list entries");
    primed_edit(edited) && !several && same_timeline(edited, simple)
}

/// Both readings of the file's tail end in the same packets, stamps and lengths, picture and sound: the edit list
/// only skips the priming (an edit that moves or cuts anything else shows in the tail). The two readings may start
/// their tail at different packets (the seek lands elsewhere), so their common last packets are compared.
fn same_timeline(edited: &Value, simple: &Value) -> bool {
    let stamps = |probe: &Value, kind: &str| -> Option<Vec<(i64, i64)>> {
        let t = track(probe, kind)?;
        Some(
            t.packets(probe)
                .filter_map(|p| Some((Track::stamp(p)?, int(&p["duration"]).unwrap_or(0))))
                .collect(),
        )
    };
    let same = |kind: &str| match (stamps(edited, kind), stamps(simple, kind)) {
        (Some(a), Some(b)) => {
            let n = a.len().min(b.len());
            n > 0 && a[a.len() - n..] == b[b.len() - n..]
        }
        _ => false,
    };
    same("video") && same("audio")
}

/// A file's passes one after the other, for mpv's `loadfile`. Its lists live in memory files (and a [`bound`] one's
/// file in its descriptor): keep it as long as mpv may still open it.
///
/// [`bound`]: PassList::bound
#[derive(Debug)]
pub struct PassList {
    url: String,
    _lists: Vec<OwnedFd>,
    _file: Option<File>,
}

impl PassList {
    /// The list of the file measured, named through its descriptor: whatever the path names by the time mpv opens
    /// it, the passes are the file's own ([`Measured`]).
    pub fn bound(m: Measured) -> std::io::Result<PassList> {
        let mut list = PassList::new(&format!("/proc/self/fd/{}", m.file.as_raw_fd()), &m.pass)?;
        list._file = Some(m.file);
        Ok(list)
    }

    /// `path` is absolute: mpv looks a relative one up next to the memory file.
    pub fn new(path: &str, pass: &Pass) -> std::io::Result<PassList> {
        let (mut item, mut unit) = (path.to_string(), pass.len);
        let mut lists = Vec::new();
        for level in 0..LEVELS {
            let fd = memfd()?;
            let mut f = File::from(fd);
            f.write_all(list(&item, unit, pass.start, level).as_bytes())?;
            item = format!("/proc/self/fd/{}", f.as_raw_fd());
            unit *= PER_LEVEL as f64;
            lists.push(OwnedFd::from(f));
        }
        Ok(PassList {
            url: item,
            _lists: lists,
            _file: None,
        })
    }

    /// What `loadfile` plays.
    pub fn url(&self) -> &str {
        &self.url
    }
}

/// The list of one level, [`PER_LEVEL`] × `item`, each `unit` seconds long.
///
/// Every segment starts [`LEAD`] before the grid its frames are on: the innermost by starting that much before the
/// file does (its frames then stand LEAD after the segment), and the outermost by leaving LEAD out of its first
/// (every frame after it is back on the grid, its segment LEAD before it).
fn list(item: &str, unit: f64, start: f64, level: u32) -> String {
    let mut s = String::from("# mpv EDL v0\n!no_chapters\n");
    for i in 0..PER_LEVEL {
        let mut from = if level == 0 { start - LEAD } else { 0.0 };
        let mut len = unit;
        if level == LEVELS - 1 && i == 0 {
            from += LEAD;
            len -= LEAD;
        }
        s.push_str(&format!(
            "%{}%{item},start={from:.9},length={len:.12}\n",
            item.len()
        ));
    }
    s
}

fn memfd() -> std::io::Result<OwnedFd> {
    // SAFETY: a NUL-terminated name; the returned descriptor is ours alone.
    unsafe {
        let fd = libc::memfd_create(c"liascape-passes".as_ptr(), libc::MFD_CLOEXEC);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(OwnedFd::from_raw_fd(fd))
    }
}

/// Which pass the list's time `t` is in, and how far into it. A hair before a pass's first frame (rounding) is that
/// pass's start, never the end of the one before.
pub fn locate(t: f64, len: f64) -> (u64, f64) {
    let k = ((t + 1e-4) / len).floor().max(0.0);
    (k as u64, (t - k * len).max(0.0))
}

/// The list's time at `pos` seconds into pass `k`: within the pass, its end included.
pub fn at(k: u64, pos: f64, len: f64) -> f64 {
    k as f64 * len + pos.clamp(0.0, len)
}

/// mpv's `end` for a list whose last pass is `k`: after its last frame and sample, before the next pass's first.
pub fn end_of(k: u64, len: f64) -> f64 {
    (k + 1) as f64 * len - LEAD / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No more than [`MEASURING_MAX`] measurements run at once: the next is refused (its load plays plain) until one
    /// ends, however long the others hang.
    #[test]
    fn measurements_in_flight_are_bounded() {
        let gate = std::sync::Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let mut started = 0;
        for _ in 0..MEASURING_MAX * 2 {
            let g = gate.clone();
            let hang = move || {
                let (open, cv) = &*g;
                let mut o = open.lock().unwrap();
                while !*o {
                    o = cv.wait(o).unwrap();
                }
            };
            if spawn_measuring(hang).is_ok() {
                started += 1;
            }
        }
        // Let them all go before judging: a failed check must not leave threads holding slots.
        let (open, cv) = &*gate;
        *open.lock().unwrap() = true;
        cv.notify_all();
        assert_eq!(started, MEASURING_MAX, "measurements let run at once");
        let t = Instant::now();
        while MEASURING.load(std::sync::atomic::Ordering::SeqCst) > 0 && t.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(spawn_measuring(|| {}).is_ok(), "a measurement refused after the others ended");
    }
    use serde_json::json;

    /// An ffprobe answer: `streams` as (codec_type, time_base, start_time, initial_padding), `packets` as
    /// (stream_index, pts, duration, flags).
    fn probe(format: &str, streams: &[(&str, &str, &str, i64)], packets: &[(i64, i64, i64, &str)]) -> Value {
        json!({
            "format": {"format_name": format, "start_time": "0.000000"},
            "streams": streams.iter().enumerate().map(|(i, (k, tb, st, pad))| json!({
                "index": i, "codec_type": k, "time_base": tb, "start_time": st, "initial_padding": pad,
                "disposition": {"default": 1, "attached_pic": 0}
            })).collect::<Vec<_>>(),
            "packets": packets.iter().map(|(s, pts, d, f)| json!({
                "stream_index": s, "pts": pts, "dts": pts, "duration": d, "flags": f
            })).collect::<Vec<_>>(),
        })
    }

    const MP4: &str = "mov,mp4,m4a,3gp,3g2,mj2";

    /// 30 fps H.264 in MP4 (time base 1/15360) ending at 2.0 s, AAC in 1/48000 ending at `audio_end` samples.
    fn mp4(audio_end: i64) -> Value {
        probe(
            MP4,
            &[("video", "1/15360", "0.000000", 0), ("audio", "1/48000", "0.000000", 1024)],
            &[(0, 30208, 512, "___"), (0, 30720 - 512, 512, "K__"), (1, audio_end - 768, 768, "K__")],
        )
    }

    /// A pass is the longer of picture and sound, plus LEAD, on the picture's grid of stamps.
    #[test]
    fn a_pass_spans_its_longest_stream_on_the_pictures_grid() {
        let grid = 1.0 / 15360.0;
        // Sound 13 ms longer than the picture: the pass is the sound's, rounded up to the grid.
        let p = pass_of(&mp4(96_624)).expect("a pass");
        let want = ((2.013 + LEAD) / grid).ceil() * grid;
        assert!((p.len - want).abs() < 1e-9, "{} vs {want}", p.len);
        assert!(!p.fill, "the sound reaches the pass's end");
        // Sound 0.5 s short: the picture's pass.
        let p = pass_of(&mp4(72_000)).expect("a pass");
        assert!((p.len - ((2.0 + LEAD) / grid).ceil() * grid).abs() < 1e-9, "{}", p.len);
        // Matroska's 1 ms stamps: a grid of 1 ms.
        let mkv = probe(
            "matroska,webm",
            &[("video", "1/1000", "0.000000", 0), ("audio", "1/1000", "0.000000", 0)],
            &[(0, 1967, 33, "K__"), (1, 1979, 21, "K__")],
        );
        let p = pass_of(&mkv).unwrap();
        assert!((p.len - 2.001).abs() < 1e-9, "{}", p.len);
    }

    /// Sound that leaves more than a frame of a pass open is the file's own silence and is filled in; less is played
    /// back to back. Matroska's stamps make a 4 s PCM track's last packet end 1 ms early (3989 + 10 for 3989.33 +
    /// 10.67): with a 2 ms threshold that filled, and the filter's held-back gaps made a 112-sample hole every
    /// other wrap.
    #[test]
    fn a_pass_fills_only_a_frame_or_more_of_missing_sound() {
        let fill = |probe: &Value| pass_of(probe).expect("a pass").fill;
        let mkv = probe(
            "matroska,webm",
            &[("video", "1/1000", "0.000000", 0), ("audio", "1/1000", "0.000000", 0)],
            &[(0, 3967, 33, "K__"), (1, 3968, 21, "K__"), (1, 3989, 10, "K__")],
        );
        assert!(!fill(&mkv), "Matroska's rounding of a sound as long as its picture");
        assert!(!fill(&mp4(96_000)), "sound as long as the picture");
        assert!(!fill(&mp4(96_000 - 480)), "10 ms short at 30 fps: less than a frame");
        assert!(fill(&mp4(96_000 - 1920)), "40 ms short at 30 fps: more than a frame");
        assert!(fill(&mp4(72_000)), "half a second of the pass has no sound");
        // A frame's length from the step between the last two when the packets don't say: 60 fps, 25 ms short.
        let stepped = probe(
            MP4,
            &[("video", "1/15360", "0.000000", 0), ("audio", "1/48000", "0.000000", 0)],
            &[(0, 30464, 0, "___"), (0, 30720, 0, "K__"), (1, 96_000 - 1200 - 1024, 1024, "K__")],
        );
        assert!(fill(&stepped));
        // At 144 fps a 10 ms gap is more than a frame.
        let fast = probe(
            MP4,
            &[("video", "1/14400", "0.000000", 0), ("audio", "1/48000", "0.000000", 0)],
            &[(0, 28700, 100, "K__"), (1, 96_000 - 480 - 1024, 1024, "K__")],
        );
        assert!(fill(&fast));
        let silent_tail = probe(
            MP4,
            &[("video", "1/15360", "0.000000", 0), ("audio", "1/48000", "0.000000", 0)],
            &[(0, 30208, 512, "K__")],
        );
        assert!(pass_of(&silent_tail).unwrap().fill);
        // No sound at all: nothing to fill.
        let mute = probe(MP4, &[("video", "1/15360", "0.000000", 0)], &[(0, 30208, 512, "K__")]);
        assert!(!pass_of(&mute).unwrap().fill);
    }

    /// A file that starts before 0 plays from there, as mpv plays it alone: an EDL's `start` is the file's own time
    /// (mpv's default for it is the file's start), so a pass from 0 would cut that head off every pass.
    #[test]
    fn a_pass_starts_where_the_file_does_even_before_0() {
        let grid = 1.0 / 15360.0;
        let mut early = mp4(96_000);
        early["format"]["start_time"] = json!("-0.500000");
        early["streams"][1]["start_time"] = json!("-0.500000");
        let p = pass_of(&early).expect("a pass");
        assert_eq!(p.start, -0.5);
        let want = ((2.5 + LEAD) / grid - 1e-6).ceil() * grid;
        assert!((p.len - want).abs() < 1e-9, "{} vs {want}", p.len);
        assert!(list("/m/n.mkv", 2.5, p.start, 0).lines().nth(2).unwrap().contains(",start=-0.500020000,"));
    }

    /// A last packet without a duration lasts as long as the step to it: the pass ends after that frame (or that
    /// sound), not on it.
    #[test]
    fn a_pass_counts_a_last_packet_without_a_duration() {
        let grid = 1.0 / 15360.0;
        // 60 fps, the last frame at 2.0 s: the picture ends at 2.0167 s.
        let picture = probe(MP4, &[("video", "1/15360", "0.000000", 0)], &[(0, 30464, 0, "___"), (0, 30720, 0, "K__")]);
        let p = pass_of(&picture).expect("a pass");
        let want = ((2.0 + 1.0 / 60.0 + LEAD) / grid - 1e-6).ceil() * grid;
        assert!((p.len - want).abs() < 1e-9, "{} vs {want}", p.len);
        // Sound that ends a 1024-sample packet after 2.0 s, its last two packets without durations.
        let sound = probe(
            MP4,
            &[("video", "1/15360", "0.000000", 0), ("audio", "1/48000", "0.000000", 0)],
            &[(0, 30208, 512, "K__"), (1, 96_000 - 1024, 0, "K__"), (1, 96_000, 0, "K__")],
        );
        let p = pass_of(&sound).expect("a pass");
        let want = ((2.0 + 1024.0 / 48_000.0 + LEAD) / grid - 1e-6).ceil() * grid;
        assert!((p.len - want).abs() < 1e-9, "{} vs {want}", p.len);
    }

    /// A file replaced by another of the same size and modification time (moved over it, or changed with its time
    /// kept) is a new version: measured again.
    #[test]
    fn a_replaced_file_is_a_new_version() {
        let dir = std::env::temp_dir().join(format!("passes-version-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.mp4"), dir.join("b.mp4"));
        std::fs::write(&a, b"one").unwrap();
        std::fs::write(&b, b"two").unwrap();
        let t = std::fs::metadata(&a).unwrap().modified().unwrap();
        File::options().write(true).open(&b).unwrap().set_modified(t).unwrap();
        let path = a.to_str().unwrap().to_string();
        let before = version(&path);
        std::fs::rename(&b, &a).unwrap();
        let moved = version(&path);
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&a, b"six").unwrap();
        File::options().write(true).open(&a).unwrap().set_modified(t).unwrap();
        let rewritten = version(&path);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(before.is_some(), "a regular file has a version");
        assert_ne!(before, moved, "another file moved over it");
        assert_ne!(moved, rewritten, "rewritten in place, its time put back");
    }

    /// A probe that gave no answer (it timed out on a stalled mount, it failed on an I/O error, no ffprobe started) is
    /// asked again at the next load, and so is a simple reading that went unanswered; what an answer said is kept.
    #[test]
    fn an_unanswered_probe_is_asked_again() {
        let dir = std::env::temp_dir().join(format!("passes-unanswered-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.mp4"), dir.join("b.mp4"));
        std::fs::write(&a, b"clip").unwrap();
        std::fs::write(&b, b"clip").unwrap();
        let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
        let read = |_: &str, _: bool| Some((mp4(96_000), String::new()));
        let asked_again = |_: &str, _: bool| -> Option<Probed> { panic!("an answer asked again") };
        assert!(measure_with(a, |_, _| None).is_none());
        let edited_only = |_: &str, simple: bool| if simple { None } else { read(a, false) };
        let first = measure_with(a, edited_only).map(|m| m.pass).expect("a pass once the probe answers");
        assert!(!first.simple_edits, "read simply with no simple reading");
        let pass = measure_with(a, read).map(|m| m.pass).expect("a pass");
        assert!(pass.simple_edits, "the simple reading asked again");
        assert_eq!(measure_with(a, asked_again).map(|m| m.pass), Some(pass));
        assert!(measure_with(b, |_, _| None).is_none());
        assert!(measure_with(b, read).is_some(), "a failed probe asked again");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file replaced while it is measured plays plain and is asked again: the answer may be the old one's, and a
    /// list of its passes over the new file would cut it or hold its last picture at every wrap.
    #[test]
    fn a_file_replaced_while_measured_is_asked_again() {
        let dir = std::env::temp_dir().join(format!("passes-replaced-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.mp4"), dir.join("b.mp4"));
        std::fs::write(&a, b"old").unwrap();
        std::fs::write(&b, b"new").unwrap();
        let path = a.to_str().unwrap();
        let during = measure_with(path, |_, _| {
            let _ = std::fs::rename(&b, &a);
            Some((mp4(96_000), String::new()))
        });
        let after = measure_with(path, |_, _| Some((mp4(96_000), String::new())));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(during.is_none(), "the old file's pass for the new one");
        assert!(after.is_some(), "the new file, measured");
    }

    /// What can't be measured plays plain: no moving picture, an image format, a still-short pass, no packets.
    #[test]
    fn stills_and_unknowns_play_plain() {
        let audio_only = probe(MP4, &[("audio", "1/48000", "0.000000", 0)], &[(0, 47_000, 1024, "K__")]);
        assert_eq!(pass_of(&audio_only), None);
        for f in ["gif", "image2", "png_pipe", "webp_pipe"] {
            let p = probe(f, &[("video", "1/100", "0.000000", 0)], &[(0, 200, 10, "K__")]);
            assert_eq!(pass_of(&p), None, "{f}");
        }
        let short = probe(MP4, &[("video", "1/15360", "0.000000", 0)], &[(0, 0, 512, "K__")]);
        assert_eq!(pass_of(&short), None, "a 33 ms pass");
        let empty = probe(MP4, &[("video", "1/15360", "0.000000", 0)], &[]);
        assert_eq!(pass_of(&empty), None);
        let mut cover = probe(MP4, &[("video", "1/90000", "0.000000", 0)], &[(0, 0, 900_000, "K__")]);
        cover["streams"][0]["disposition"]["attached_pic"] = json!(1);
        assert_eq!(pass_of(&cover), None, "cover art isn't a picture");
    }

    /// The edit list is read the simple way only when that changes nothing but the priming: one edit (ffmpeg warns of
    /// more when it reads them the simple way: an edit in the middle shows in neither tail) and the same tail.
    #[test]
    fn simple_edits_only_for_a_primed_mp4_with_one_edit_and_the_same_tail() {
        let edited = mp4(96_000);
        assert!(primed_edit(&edited));
        assert!(same_timeline(&edited, &mp4(96_000)));
        assert!(reads_simply(&edited, &mp4(96_000), ""));
        let several = "[mov,mp4,m4a,3gp,3g2,mj2 @ 0x5581] multiple edit list entries, Use -advanced_editlist to \
                       correctly decode otherwise a/v desync might occur\n";
        assert!(!reads_simply(&edited, &mp4(96_000), several), "several edits");
        // The simple reading's tail starting a packet earlier (its seek landed there) is the same tail.
        let mut earlier = mp4(96_000);
        let first = earlier["packets"][2].clone();
        let mut extra = first.clone();
        extra["pts"] = json!(96_000 - 768 - 1024);
        extra["duration"] = json!(1024);
        earlier["packets"] = json!([earlier["packets"][0], earlier["packets"][1], extra, first]);
        assert!(same_timeline(&edited, &earlier));
        assert!(!same_timeline(&edited, &mp4(97_024)), "a sound tail of another length");
        let mut moved = mp4(96_000);
        moved["packets"][0]["pts"] = json!(30208 + 1024);
        assert!(!same_timeline(&edited, &moved), "a picture moved by its edit");
        let mut unprimed = mp4(96_000);
        unprimed["streams"][1]["initial_padding"] = json!(0);
        assert!(!primed_edit(&unprimed));
        let mut mkv = mp4(96_000);
        mkv["format"]["format_name"] = json!("matroska,webm");
        assert!(!primed_edit(&mkv), "only MP4's edit lists");
    }

    /// Positions map to passes and back; a hair before a pass's start is that pass; the end sits between a pass's
    /// last moment and the next one's first.
    #[test]
    fn list_time_maps_to_passes_and_back() {
        let len = 2.013;
        assert_eq!(locate(0.0, len), (0, 0.0));
        let (k, pos) = locate(5.0 * len + 1.25, len);
        assert_eq!(k, 5);
        assert!((pos - 1.25).abs() < 1e-9);
        let (k, pos) = locate(7.0 * len - 1e-6, len);
        assert_eq!(k, 7, "rounding just before pass 7's first frame");
        assert_eq!(pos, 0.0);
        assert!((at(3, 0.5, len) - (3.0 * len + 0.5)).abs() < 1e-9);
        assert_eq!(at(3, 9.0, len), 4.0 * len, "clamped to the pass");
        let e = end_of(4, len);
        assert!(e < 5.0 * len && e > 5.0 * len - LEAD);
    }

    /// Every segment of every level starts LEAD before the frames it holds, but the very first, which starts on
    /// them; each level repeats the one below PER_LEVEL times.
    #[test]
    fn each_level_repeats_the_one_below() {
        let l0 = list("/m/a,b.mp4", 2.0, 0.0, 0);
        let lines: Vec<&str> = l0.lines().collect();
        assert_eq!(lines[..2], ["# mpv EDL v0", "!no_chapters"]);
        assert_eq!(lines.len() as u64, 2 + PER_LEVEL);
        assert_eq!(lines[2], "%10%/m/a,b.mp4,start=-0.000020000,length=2.000000000000");
        assert!(lines[2..].iter().all(|l| *l == lines[2]));
        let top = list("/proc/self/fd/9", 256.0, 0.0, LEVELS - 1);
        let lines: Vec<&str> = top.lines().collect();
        assert_eq!(lines[2], "%15%/proc/self/fd/9,start=0.000020000,length=255.999980000000");
        assert_eq!(lines[3], "%15%/proc/self/fd/9,start=0.000000000,length=256.000000000000");
        let mid = list("/proc/self/fd/8", 2.0, 0.0, 1);
        assert!(mid.lines().skip(2).all(|l| l.ends_with(",start=0.000000000,length=2.000000000000")));
        // A file that starts late: its passes start at its own first moment.
        assert!(list("/m/t.ts", 2.0, 1.4, 0).lines().nth(2).unwrap().contains(",start=1.399980000,"));
    }

    /// The list mpv is handed names the next level down, which names the file.
    #[test]
    fn a_pass_list_lives_in_memory_files() {
        let pass = Pass { len: 2.0, start: 0.0, fill: false, simple_edits: false, picture: Picture::default() };
        let l = PassList::new("/m/a.mp4", &pass).expect("memfd");
        let mut url = l.url().to_string();
        for _ in 0..LEVELS {
            let text = std::fs::read_to_string(&url).expect("readable through /proc");
            let item = text.lines().nth(2).unwrap().to_string();
            let (_, rest) = item[1..].split_once('%').unwrap();
            url = rest.split(",start=").next().unwrap().to_string();
        }
        assert_eq!(url, "/m/a.mp4");
    }
}
