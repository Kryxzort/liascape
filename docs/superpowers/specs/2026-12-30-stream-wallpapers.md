# Stream wallpapers

A library item that plays an address (a live camera, an HLS stream) instead of a file. The "Stream" half of
`docs/TODO.md` "Lively Wallpaper web and stream packages".

Marks: **[code]** read in this repository; **[doc]** mpv's or FFmpeg's manual; **[source]** their source at the versions
named under Sources; **[assumed]** not checked, the slice that relies on it checks it first. Unmarked = proposed here.

## In short

- The item is a normal library folder holding a small `<name>.stream` file with the address in it. Its path is that file.
- The player gets a third playable kind, `stream`, and opens the address itself; the file's path stays its identity.
- The player refuses every connection to a non-public address at the socket, so no redirect or playlist can get past it.
- A live stream never ends: in a playlist it follows the scene timing. A drop holds the last picture and reconnects.

## What a user sees

**Adding.** Import's link field takes a stream's address as it takes a video's today. The backend asks the address once
and decides, so there is nothing to choose:

| the address answers with | what happens |
|---|---|
| a video or picture file | downloaded, as now (`LinkImportOps.DirectAsync`) **[code]** |
| an HLS playlist (`#EXTM3U` with `#EXT-X-` lines), endless MPEG-TS or camera MJPEG | a stream item |
| a web page | refused as now; the web player's worker may take it later |

A Lively package that names such an address becomes the same item, with the package's title, author and picture. A package
is imported without asking its address anything, as today ("nothing is ever fetched" **[code]** `LivelyPackage.cs`).

**The card** shows the package's picture, else a plain tile with the address's host name; after the first successful play,
a frame of the stream. It has a "Live" tag. No moving preview, on hover or in the switcher: a grid must not open streams.
The app's background keeps the last video, as it does while a scene plays (`WallpaperBg.tsx`) **[code]**.

**While it plays:**

| moment | on the desktop | in the app |
|---|---|---|
| connecting | the old wallpaper, until the first frame; then the usual transition | "Connecting" on the card |
| no answer within 20 s | the old wallpaper stays | the error modal: "<title> isn't answering" |
| after login, with nothing older to show | the item's picture | "Connecting", then "Offline, trying again" |
| connection lost | the last picture, silent; reconnects by itself, then plays on live | "Reconnecting", after 30 s "Offline" |

**What the usual controls mean:**
- *Alone*: it plays until something else is picked. *Timed rotation*: the same as any item.
- *Switch when a video ends*: a live stream has no end, so it follows the scene timing (its own time, or the minimum, else
  the maximum), exactly as scenes do. Offline when its turn comes: skipped this time and tried again on a later round.
- *Pause and "pause behind windows"*: the picture stands still. After 10 s the connection closes, so nothing is
  downloaded unseen; resuming reconnects and shows now, not the moment it was paused at.
- *Volume, mute, per-screen volume*: as for a video. "Normalize volume" doesn't apply yet (nothing to measure ahead).
- *Speed*: always 1x; the slider is shown, off, with the reason.
- *Undo of a delete* brings the item back, address and place in playlists included; *Resume from last*, never a position.

An HLS address of a finished recording has a length, so it loops and rotates like a video; each loop downloads it again.

## How it is stored

Recommended: `imported/<name>/<name>.stream`, JSON `{"address": "https://…"}`, mode 0600 (an address may carry a key).
The file is the truth for the address; the index entry holds the title and tags. Its `SourceUrl` is the address without user
name, password and query: every user of the PC can read `index.json` and a delete's record in the trash, which repeats it.
Whether two items are the same stream is asked of their files, not of `SourceUrl` (`LibraryService.SameItem`).
This copies how a preset plays: its own path is the identity, a second prop (`scene_dir`) says what to load
(`LiascapePlayerMedia.SourceProps`, `docs/decisions.md` § Play a preset as its own item) **[code]**. Here the prop is
`address`, read from the file by `SourceProps`.

Every place that takes a path, checked **[code]**:

| place | with `<name>.stream` |
|---|---|
| `LibraryStore.Locate`, `Removed`, `GetMeta` (volume, per-screen values, hidden, playlists' gone check) | works: a real path under the library |
| `LibraryService.BuildItem` / `ResolveItemMedia` | needs `.stream` added, before the "first video in the folder" fallback |
| `PlayerHelper.IsScenePath` (no extension = scene) | works: it has an extension |
| playlists, sessions, the switcher, `recent.json`, `hidden`, `resume.json`, `playlist-moves.json` | works: they keep it as a string |
| `Trash` / Undo | works: it moves the folder; removing a playing item is the ordinary path |
| `SourceProps` `kind` (image by extension, else video) | needs `stream`; without it mpv would open the JSON file |
| `EnsureLoudnessAsync` | must skip it: ffprobe finds no audio in the file, stores `LoudnessSkip`, and "Sound from" then treats the stream as silent (`LoudnessLufs`) |
| `BackfillLoudnessAsync`, `VIDEO_RE` (previews), `WallpaperBg` | skip it already: not a video extension |
| `LibraryFactsOps` frame size and length | must skip it; the size comes from the player once it plays |
| `/media` and "open in your default app" (`ApiSecurity`, extension families) | refused already; the sidebar offers Copy address |
| player snapshot / restore, programs' item props | work: `address` is one more stored prop; the saved position must be ignored |

Alternatives, and why not:
- **The address as the item's path.** `Path.GetFullPath` turns `https://a/b` into a file name under the working folder,
  `Locate` finds no item for it, so volume, trash and the "gone from the library" check all miss it, and any address ever
  put in a playlist or a session would be playable without being an item. Many files to change, and the riskiest shape.
- **The address in `index.json` only, the folder as the path.** A path with no extension is a scene everywhere, an index
  that is lost or rebuilt loses the wallpaper itself, and a trashed folder holds nothing to bring back.

## The player

Today **[code]** (`src/player/src/sources/mpv.rs`, `recipes/transition.rs`, `recipes/program/`):
- A new load keeps the old file's last frame up until the new one is Ready: a reconnect needs no new way to hold a picture.
- A switch gives up on a video that isn't Ready in 10 s (`READY_TIMEOUT`); only a `loading` scene gets longer.
- A video without a length would be cut by "switch when it ends" about 10 s after its minimum (`ALIGN_SLACK`).
- An `Error` in a rotation marks the item broken until the list changes.
- A dropped connection that mpv takes for the end arrives as `Ended` (`keep-open=yes`).
- `send_load` writes `demuxer-lavf-o` at a load and can clear it: a stream's own value has to be made there.

Changes:
- **Kind `stream`, props `address` (refused unless http or https, without a user name) and `stream_state` (read-only:
  `connecting`, `playing`, `reconnecting`, `offline`).** `path` stays the `.stream` file in events, logs and `/current`.
  mpv's own error lines name addresses: they are cut down to the host before they are logged.
- **Opening:** `network-timeout` 10 s; the switch waits 20 s for a stream. A name lookup can't be interrupted, so a
  source closed during one is left to the reaper thread **[assumed]** that this never holds the loop; slice 2 tests it
  with a DNS server that doesn't answer.
- **Dropped** = an `Error`, an `Ended` on a source with no length, or no new picture for 15 s while unpaused. The last is
  needed: FFmpeg re-reads a live playlist that stopped growing up to 1000 times before it gives up **[doc]**.
- **Reconnecting** is the player's, a new `load` after 1, 2, 4, 8, 16, 30 s, then every 5 minutes. FFmpeg's `reconnect*`
  options **[doc]** stay off: they sleep inside the demuxer, where the state above can't see them.
- **`Error` is sent only after 30 s of failing**, so a rotation rides out a short drop and then moves on. Its mark on a
  stream ends after 10 minutes; a file's stays as it is.
- **Rotation:** `PlayKind::Stream` takes the scene row of `item_rule`, unless the source reports a length (then Video).
- **Transitions:** in, from the first frame; out, from the live picture or, after a drop, its last frame: as a video does.
- **Pause:** at 10 s the source closes its connection and keeps its texture; resuming is a reconnect.
- **Limits:** the buffer is at most 32 MiB ahead and none behind, whatever "Demuxer" settings say; speed 1;
  `hls-bitrate` 25 Mbit/s instead of mpv's highest **[doc]**. Decoding costs what such a video costs. At 6 Mbit/s
  a stream downloads about 2.7 GB an hour; the import dialog says that a stream uses data while it plays.
- **One network stack:** `curl-enabled=no` where the option exists (mpv 0.42 fetches http through libcurl by default
  **[doc]**), so everything below is proved once. The guard covers both anyway.
- **`tls-verify=yes`:** older builds default to no **[doc]**. That the AppImage finds the system's certificates is
  **[assumed]**; slice 2 checks it.

## Security

The backend's own fetches connect through `ApiSecurity.ConnectPublic`: every address a name resolves to must be public, and
the socket goes to one of those very addresses, so redirects and changing DNS answers are covered **[code]**. mpv has no such
hook. Four ways out of a hostile address, and what stops each:

| way out | what happens without us | stopped by |
|---|---|---|
| a redirect to `http://192.168.1.1/` or to this machine | followed: http is always allowed | the guard |
| a playlist naming a private address | mpv always considers http links safe **[doc]**; FFmpeg fetches them **[source]** | the guard |
| a playlist naming `file:///…` | FFmpeg allows all protocols by default **[doc]**; HLS accepts local files with a media extension **[source]** | the whitelist |
| a name that resolves to a private address, or changes between check and use | connected | the guard |

**1. The guard (recommended, always on).** The player exports its own `connect`, which every library in the process calls. It
passes on everything but internet sockets; for those it reads the numeric address about to be connected to and answers
`EACCES` unless it is public (the same table as `ApiSecurity.IsPublic`). There is no gap between checking and connecting,
and it doesn't matter who asked: first address, redirect, playlist, key, segment, FFmpeg or libcurl (both call `connect`
**[source]**). The player already replaces a library function this way in every build, with a test that fails when the
override isn't used (`mpv/pw_loop_stop.rs`, `docs/decisions.md` § Override pw_thread_loop_stop) **[code]**, and it opens no
internet sockets of its own **[code]**. DNS on UDP port 53 is let through, for a resolver inside a library; glibc's own
lookups don't pass here **[assumed]**, tested in slice 1.

*Leaves open:* data sent without `connect` (plain UDP: closed by the whitelist); a home device with a public IPv6
address, or the router reached through its own public address (the backend has the same limit); X11 over TCP, which the
player would no longer reach.

**2. The whitelist, set beside it.** `protocol_whitelist=http,https,tls,tcp,crypto,data` in both `stream-lavf-o` (the first
request) and `demuxer-lavf-o` (what it names); exactly the same text, because FFmpeg aborts the process when the two
differ **[source]** (`avio.c`, `av_assert0`). `demuxer=+lavf` keeps mpv's own playlist, EDL, CUE and Matroska-chapter readers
out; `format_whitelist` leaves only HLS, MPEG-TS, MP4, Matroska, MJPEG and the plain audio formats HLS carries.
`access-references=no` can't be used: it blocks the playlist's own segments **[source]**.
*Leaves open on its own:* every private http address. It is needed for local files, never enough alone.

**3. No system proxy.** FFmpeg takes `http_proxy` from the environment **[source]**, and a proxy would look names up for us,
out of the guard's sight. The player sets `no_proxy=*` for itself, as the backend's clients set `UseProxy = false`.

**Not chosen: a loopback proxy in the player or the backend.** The backend may be gone while the player plays on, so it
could only be the player's. It would see every fetch only if mpv always used it, which the manual denies for https **[doc]**
(FFmpeg's TLS code does pass it on **[source]**, so this rests on undocumented behaviour) and which the environment's
`no_proxy` switches off **[doc]**. It would also be an open door for other programs on the machine, and still need the guard.

**The backend** asks an address only through `HttpClientProvider`, at most 64 KB, and never hands one to ffmpeg or ffprobe,
which are other processes without the guard.

**Proof** (`scripts/test-stream-guard.sh`, in its own network namespace with a public-looking address and `10.0.0.1` both on
its loopback, a small server on each that counts connections): a stream on the public one plays; a redirect, a variant, a
segment, a key, a DNS answer and a plain address leading to the private one or to 127.0.0.1 each end offline, with
**zero** connections counted there; a playlist naming a local clip never opens it (`strace -e openat`). RED first: the same
cases with the guard and the whitelist off must be counted. The C# and Rust address tables are checked against one list.

## YouTube: not in the first version

mpv needs yt-dlp for a YouTube page, and the player turns that hook off (`SCRIPT_TRIMS`) **[code]**; the AppImage's mpv has
no Lua to run it with **[code]**. It would take yt-dlp installed and kept current by the user, a resolver the player can start without the
backend, again at reconnects because resolved addresses expire, and its own answer to the guard, since yt-dlp is another
process; YouTube's terms may forbid it (all **[assumed]**). The import says "YouTube pages can't be played as a wallpaper".

## Where the web player meets this

- `LivelyPackage.KindOf` sends a package's address here only when its name says it is a stream (`.m3u8`, `.ts`, `.mjpg`,
  `.mjpeg`); every other address is a web page, which is the web player's to take or skip with a reason.
- That player runs its own network code in its own process: the guard here does not cover it.
- Both add a kind to `LibraryItem`, `ResolveItemMedia`, `SourceProps`, `PlayKind` and the card's tag: whoever lands second
  rebases onto one `kind` field instead of a second flag.

## Slices

| # | what | usable by itself | guard test | size |
|---|---|---|---|---|
| 1 | The connect guard and `no_proxy` in the player | nothing visible; closes the hole before anything opens an address | `test-stream-guard.sh` with a test-only opener; the shared address list | small, ~200 lines |
| 2 | Kind `stream`: open, whitelist, timeouts, limits, first frame | `liascape ctl transition` plays an address | `test-stream-guard.sh` whole; `tests/api.rs` in from and out to video, scene and still | medium, ~500 |
| 3 | Drops, reconnects, pause, restore | a stream survives a night | `tests/api.rs` with a server that stops, stalls, returns; paused past 10 s | medium, ~500 |
| 4 | The library item, the pasted link, the card, "Connecting" / "Offline" | the feature for a single wallpaper | `test-item-actions.sh` § stream; `probe-import.js`, a card and a sidebar cell | large, ~800 |
| 5 | Rotations: the scene row, the mark that ends, Next / Previous | streams in playlists | `tests/program.rs`: timer, on end, all offline, back online | small, ~200 |
| 6 | Lively stream packages | dropped folders and zips | `test-folder-import.sh` § lively | small, ~150 |
| 7 | The card's own picture, taken from the player after the first play | nicer cards | `test-item-actions.sh` § stream picture | small, ~200 |

Until slice 5 lands, adding a stream to a playlist is refused with that reason. Loudness for streams (measured while it
plays, as scenes are) is a later item, not part of these.

## For the owner

1. **Leave YouTube out of the first version?** Recommended: yes. *If yes:* its links say they can't be played.
2. **Close the connection when a stream is paused or hidden behind windows for 10 s?** Recommended: yes; it saves data and
   power. *If yes:* coming back shows the last picture for a second or two, then the live one.
3. **In a playlist that switches when videos end, treat a stream like a scene?** Recommended: yes. *If yes:* the scene
   timing decides, and with none set it stays until you switch.
4. **Offline: keep the last picture, and in a playlist move on after 30 s?** Recommended: yes. *If yes:* no black screen and
   no "offline" text on the desktop; only the app says it.
5. **No cameras on the home network in the first version?** Recommended: yes, the same rule as every other fetch. *If yes:*
   an address such as `192.168.1.20` is refused with that reason. An opt-in per item could come later.

## Sources

mpv's manual (`DOCS/man/options.rst`) at 0.41.0, the version `flake.lock` pins, and 0.42.0:
`--load-unsafe-playlists`, `--access-references`, `--http-proxy`, `--network-timeout`, `--tls-verify`, `--hls-bitrate`,
`--curl-enabled`, <https://mpv.io/manual/stable/>; its `demux_lavf.c`, `stream_lavf.c`, `stream_curl.c`. FFmpeg's
<https://ffmpeg.org/ffmpeg-protocols.html> (`protocol_whitelist`, `reconnect*`) and
<https://ffmpeg.org/ffmpeg-formats.html> (hls `m3u8_hold_counters`); `avio.c`, `hls.c`, `http.c`, `tls.c`, `network.c` at 8.0
and the pinned 9.0.2. curl's `cf-socket.c`. Nothing was run: the proofs above are slice 1's and 2's. Lively: its wiki only (one page, "Lively Wallpaper File"), which says nothing about stream packages.
