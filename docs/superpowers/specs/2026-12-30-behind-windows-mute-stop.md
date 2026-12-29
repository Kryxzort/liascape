# Behind windows: Mute and Stop beside Pause (2026-12-30)

**Status: a proposal, not approved; nothing here is built.** § 7 has the two questions for the owner, each with the
default that holds if nobody answers. What mute, pause and stop mean, how they add up and what wins follow the rules
system's design (its own spec); this one only applies them to windows covering the wallpaper.

**Recommendation:** replace "Pause behind windows" with two rows, one for a maximized window and one for a fullscreen
one, each offering Keep playing, Mute, Pause and Stop. Both start on Pause, which is what happens today.

## 1. Today

- **What covers:** a fullscreen window, or a fullscreen or maximized one, by the setting's choice (`off`, `fullscreen`,
  `maximized`, the default). It has to be on screen; focus doesn't matter. An ordinary window never covers, however large.
- **Which screens:** the hold is one for the whole player. It starts once every screen showing a wallpaper has been
  covered for 300 ms and ends as soon as one isn't. With a wallpaper of its own per screen, a covered screen therefore
  plays on until the others are covered too.
- **What pauses:** picture, sound (faded), a running transition, and the playlist's countdown and play time. All carry
  on from the same point. The user's own pause is a separate value and survives.
- **Where it can't act:** Plasma tells the player nothing about windows, so Settings marks the row. Sway has no
  maximized state. Where only wlr-foreign-toplevel exists, a window on a hidden workspace also counts. GNOME can't show
  the wallpaper at all.

Sources: `src/player/src/signal/`, `docs/player/modules/signals.md`, `FeatureHealth.cs`.

## 2. Wallpaper Engine

- **Documented:** it pauses in games by default, and "Other application fullscreen" can be set to "Stop (free memory)",
  which removes all wallpapers from memory
  ([performance](https://help.wallpaperengine.io/en/performance/game.html)). Rules per application can mute, pause, stop
  or keep running ([rules](https://help.wallpaperengine.io/en/functionality/applicationrules.html)). A playlist has
  "Allow wallpaper to change while paused"
  ([focus loss](https://help.wallpaperengine.io/en/general/focusloss.html)).
- **Reported in its Steam forum:** separate rows for another application focused, maximized, fullscreen and playing
  audio, and for the display asleep; "Keep running" for maximized and fullscreen; a pause per monitor, which one user
  says doesn't separate monitors showing the same cloned wallpaper.
- **Inferred, not checked in the program:** that every row offers Mute, and that the plain Windows wallpaper shows
  while it is stopped.

"Focused" is left out here: a covered wallpaper is one that can't be seen. It is a trigger for the rules system.

## 3. What the choices mean

| | Mute | Pause (today) | Stop |
|---|---|---|---|
| picture | plays on | stands still | stands still on its last frame |
| sound | fades out | fades out | fades out |
| playlist's clock | runs, switches happen | stands | stands |
| memory | kept | kept | decoder or scene process freed; one still picture per wallpaper stays |
| way back | sound fades in | carries on at once | the still at once, motion once it has loaded again |

- **Mute saves no work.** It is for see-through or tiled setups where the picture still shows.
- **Stop's way back:** warm scenes measured 375–459 ms to load, a first-ever load 661–818 ms, one heavy scene 7 s
  (`docs/player/modules/scene-worker.md`, `scene-source.md`). A video's reopening isn't measured. The user sees the last
  frame until then, never black. Video and scene continue from the position they had.
- **Stop pauses at 300 ms and frees at 3 s covered.** A window that is fullscreen only briefly then costs no reload.
  3 s is also how long video memory must be low before the low-memory stop acts.
- **Several screens:** each screen gets the choice for the window on it (an uncovered one: Keep playing), and the
  mildest of them applies: Keep playing, Mute, Pause, Stop. One screen maximized on Pause and one fullscreen on Stop
  gives Pause. This is today's "every screen must be covered", with more than one level.

## 4. Together with everything else

| with | behaviour | to build on |
|---|---|---|
| pause by hand | untouched by all three; after a Stop the wallpaper comes back paused on its frame | `player.user_paused` beside the holds |
| Play or unmute pressed while covered | overrules the choice until the window goes, as the rules design has it. Today Play changes nothing while covered | `automute.release`; matrix `cover:pause` and `cover:pauseResume` change |
| Stay paused when switching | Mute: as with no window. Pause, Stop: the switch waits for the window to go, then the setting applies | `paused_switch_waits_out_a_cover_hold` |
| auto-mute | two separate mutes; silent while either holds | `gain.automute`, plus the rules design's `gain.rules` slot |
| volumes, mute per screen, "Sound from" | separate gains that add up; a change made while covered is there afterwards | the gain slots, matrix `cover:volume` |
| a wallpaper per screen | the mildest choice for all of them, as today. Judging each wallpaper alone comes with the rules design's per-screen slice, for windows and rules at once | `cover_rule` |
| one picture across screens | one source, so one state: every screen of it has to be covered | `out:<c>.span` |
| timed and on-end switches | Mute: they run, and the next wallpaper starts silent. Pause, Stop: they wait | `cover_hold_freezes_a_program` |
| a transition running | Mute: plays on. Pause: freezes mid-way and resumes. Stop: finishes on still frames (10 s at most), then frees | `low_vram_lets_a_running_transition_finish` |
| a switch asked for while stopped | the new one loads when the window goes; the old one never reopens and stays its last frame until the transition | `low_vram_apply_while_held_plays_once_memory_allows` |
| scenes | Mute: frame rate and throttling unchanged. Stop ends the worker, which doesn't count as a crash. The spare worker goes too, and no scene is prepared ahead | the low-memory stop, the prewarm's pause check |
| per-scene memory cap | a scene the cap stopped stays stopped when the window goes | `scene_vram_limit_mib` |
| video memory runs low | one stop with two reasons; memory comes back when both are gone. What the wallpaper needs is remembered from the first stop, since by the second there is nothing left to measure. "Switch to a lighter one" waits for the window to go | `VramHold`, its reserve |
| restart or crash | nothing covered is saved as the user's choice. After a crash the wallpaper starts held until the windows are read; under Stop it loads once for its picture, then frees. A login starts free | the snapshot, as the rules design has it |

No combination needs a feature switched off. The one hard limit is the desktop: without window information no choice can
act (§ 1), and on Sway the maximized row never does. Settings says so on the row.

**The rules system later:** the three actions are its `mute`, `pause` and `stop` effects, with windows as one more
reason beside its rules, below the whole list, so its "Keep playing" exception reaches them.

## 5. The setting

In Playback, in place of "Pause behind windows", both at the basic level:

- **When a window is maximized**: Keep playing, Mute, Pause, Stop (free memory)
- **When a window is fullscreen**: the same

The names follow "When video memory runs low", as does "Stop (free memory)". The hint explains the chosen option and is
the same for both rows:

- Mute: "the picture plays on without sound. All its monitors have to be covered."
- Pause: "picture, sound and playlist wait. All its monitors have to be covered."
- Stop: "also frees its memory and shows its last frame. It needs a moment to come back. All its monitors have to be
  covered."
- Keep playing: no hint.

Settings keys `whenMaximized` and `whenFullscreen` (`play`, `mute`, `pause`, `stop`; default `pause`), live, each with
its player property. `pauseWhenCovered` goes without conversion: its default equals the new ones, and any other choice
has to be made once more (`fullscreen` is Keep playing + Pause, `off` is Keep playing twice).

## 6. Steps, each landable alone

1. **Two rows, Keep playing and Pause only.** The level per screen and the mildest-wins rule in `signal/covered.rs`,
   the two settings end to end, Sway's note. Tests: a unit table `cover_level_is_the_mildest_of_the_screens`; the
   `cover_*` tests in `src/player/tests/api.rs`; matrix `cover:modeLive`, `cover:default`; probe-expert's reset cells;
   `test-settings-merge.sh`, the adapter test.
2. **Mute.** The `gain.rules` slot, ramped on the unpaused clock. Tests: `cover_mute_keeps_the_picture_and_the_rotation`,
   `cover_mute_and_automute_release_apart`, `a_switch_under_a_cover_mute_starts_silent`; matrix `cover:muteAction`.
3. **Stop.** The low-memory hold gets a set of reasons and the 3 s wait. The largest step. Tests:
   `cover_stop_frees_and_resumes_every_source`, `a_short_cover_never_frees`, `cover_stop_and_low_vram_release_once`,
   `cover_stop_lets_a_running_transition_finish`, `cover_stop_comes_back_paused_under_a_user_pause`,
   `cover_stop_across_a_restart`; matrix `cover:stop`. Measure a video's way back here.
4. **"Paused behind windows" in the playlist bar and tray, and Play overruling it.** Shared with the rules design's
   engine and UI; whichever lands first builds it. Tests: `play_overrules_a_cover_until_it_goes`, matrix
   `cover:pause` and `cover:pauseResume` rewritten.

If the rules engine lands first, steps 2 and 3 become its `mute` and `stop` with windows as a reason, not a second build.

## 7. Questions for the owner

1. **Two rows, or one?** **Default: two.** Only two can say "pause behind a maximized window, free the memory for a
   game". One row with the action, beside today's choice of windows, is shorter but gives both kinds the same action.
2. **What should fullscreen do on a fresh install: Pause or Stop?** **Default: Pause.** The way back stays instant, and
   when a game really runs short of video memory the low-memory stop already frees it. Stop would give every fullscreen
   game the memory at once, and every fullscreen video a reload afterwards.
