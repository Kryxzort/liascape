// The UI matrix's cells for Settings → Auto-Mute → "Only mute for media players" (autoMuteOnlyIfMprisActive), required by
// probe-matrix.js (`autoMute:mpris:*`). A module of its own so probe-matrix.js carries one line for them
// (scripts/matrix-cells-for.sh maps a change here to these cells alone).
//
// What the player reads (src/player/src/signal/mpris.rs, audio/foreign.rs): thread lia-mpris lists the names on the SESSION
// bus, reads every `org.mpris.MediaPlayer2.*` one's PlaybackStatus (Properties.GetAll of `…Player`), Identity and
// DesktopEntry (GetAll of `org.mpris.MediaPlayer2`) and the pid owning the name; with the setting on a stream counts only
// when `match_player` pairs it with a PLAYING player: its pid in the player's pid tree, else its portal app id = the
// DesktopEntry, else by NAME (the stream's binary / application.name against the DesktopEntry / Identity). The stack's
// private session bus (test-ui-matrix.sh → LIASCAPE_MPRIS_BUS) is the player's alone; fake-mpris.js owns
// org.mpris.MediaPlayer2.mxmedia on it, so a tone called "mxmedia" is that player's own sound and a tone with paplay's
// default name is a non-media app's. Signal engine only: the AudioMonitor engine asks `playerctl`, never this bus.
"use strict";
const cp = require("child_process");
const path = require("path");

const FAKE = path.join(__dirname, "fake-mpris.js");
const BUS = process.env.LIASCAPE_MPRIS_BUS || "";
const MP = "mxmedia";
const J = JSON.stringify;

module.exports = (d) => {
  const { ctl, waitFor, sleep, ui, tone, tones, stopTones, sampler, muteNow, sourcesOf, amLevel, amReady, amSkip, amReadyCheck, settingsTab, AM_SIGNAL } = d;

  // the fake player as a child: lines on its stdin flip PlaybackStatus; its stdout says `ready` and `status <value>`
  const fakes = new Set();
  async function fakeMpris(status) {
    const ch = cp.spawn(process.execPath, [FAKE, BUS, MP, MP, status], { env: { ...process.env, ELECTRON_RUN_AS_NODE: "1", NODE_OPTIONS: "" }, stdio: ["pipe", "pipe", "inherit"] });
    const f = { out: "" };
    ch.stdout.on("data", (x) => { f.out += x; });
    const flips = () => (f.out.match(/^status /gm) || []).length;
    f.set = (s) => { const n = flips(); ch.stdin.write(`${s}\n`); return waitFor(() => flips() > n, 3000, 20); };
    f.stop = () => { fakes.delete(f); try { ch.stdin.end(); } catch { /* gone */ } ch.kill("SIGTERM"); };
    fakes.add(f);
    f.up = await waitFor(() => /^ready/m.test(f.out), 5000, 50);
    return f;
  }
  const stopFakes = () => { for (const f of [...fakes]) f.stop(); };

  const probe = () => ctl.call("probe", { name: "automute" });
  // the player's reader has the fake, reading `playing`
  const seen = (playing) => waitFor(async () => {
    const m = (await probe()).mpris;
    return !!m?.available && m.players.some((p) => p.identity === MP && p.playing === playing);
  }, 6000, 100);
  // the stream of the media tone (application.name mxmedia) or the plain one, as the player's probe lists it
  const streamOf = (p, media) => (p?.streams || []).find((s) => s.verdict === "foreign" && (s.app === MP) === media);
  const mutedSamples = (c) => c.samples.filter(({ st }) => sourcesOf(st).some(([, n]) => amLevel(n) < -1));

  const enable = async (c, only) => {
    await ui(settingsTab(`m.setCheck(m.input("Mute when other apps play audio"), true, "auto-mute"); await m.sleep(400);${only
      ? ` m.setCheck(m.input("Only mute for media players"), true, "only mpris"); await m.sleep(400);` : ""}`));
    c.ready = await amReady();
  };
  const flip = (on) => ui(`m.setCheck(m.input("Only mute for media players"), ${on}, "only mpris");`);
  // the fake up, and (`wait`: the setting is on, so the reader runs) read by the player in `status`
  const start = async (c, status, wait = true) => {
    const f = await fakeMpris(status);
    c.fakeUp = f.up; if (f.up && wait) { c.want = status; c.seen = await seen(status === "Playing"); }
    return f;
  };
  const skip = (c) => amSkip(c) || (AM_SIGNAL && BUS ? false
    : (c.skip = AM_SIGNAL ? "no private session bus for the player (dbus-daemon)" : "the MPRIS mode is the Signal's: the AudioMonitor engine asks playerctl"));
  const cell = (run, check) => ({ states: ["single"], async run(c) {
      if (skip(c)) return;
      try { await run(c); } finally { stopFakes(); await stopTones(); }
    }, check(c) {
      const v = [...amReadyCheck(c)];
      if (c.fakeUp === false) v.push("the fake MPRIS player never owned its name on the stack's private bus (fake-mpris.js)");
      else if (c.seen === false) v.push(`the player's MPRIS reader never read the fake as ${c.want}: ${J(c.p?.mpris)}`);
      return [...v, ...check(c)];
    } });

  return {
    // setting on, a Playing player's own stream: muted; its stream ends: unmuted
    playing: cell(async (c) => {
      await enable(c, true); await start(c, "Playing");
      c.idle = await muteNow(false); // a Playing player with no sound mutes nothing
      const t0 = Date.now(); tone(8000, MP);
      c.mutedMs = (await waitFor(() => muteNow(true), 4000, 40)) ? Date.now() - t0 : null;
      c.p = await probe();
      await stopTones(); const t1 = Date.now();
      c.unmutedMs = (await waitFor(() => muteNow(false), 6000, 50)) ? Date.now() - t1 : null;
    }, (c) => {
      const v = [];
      if (!c.idle) v.push("muted with a Playing player and no sound");
      if (c.mutedMs == null) v.push(`the Playing media player's own stream wasn't auto-muted: ${J(c.p?.mpris)} ${J((c.p?.streams || []).map((s) => [s.app, s.verdict, s.counts, s.mpris]))}`);
      else if (streamOf(c.p, true)?.mpris?.player !== `org.mpris.MediaPlayer2.${MP}`) v.push(`muted, but not through the player's stream: ${J(streamOf(c.p, true))}`);
      if (c.unmutedMs == null) v.push("the media player's stream ended but the wallpaper stayed muted > 6 s");
      if (c.after.s.autoMuteOnlyIfMprisActive !== true) v.push("autoMuteOnlyIfMprisActive not saved on");
      return v;
    }),
    // setting on, the player Paused: its own stream (still playing) mutes nothing
    paused: cell(async (c) => {
      await enable(c, true); await start(c, "Paused");
      tone(6000, MP); const stop = sampler(c, 40); await sleep(3500);
      c.duringTone = tones.size > 0; c.p = await probe(); await stop();
    }, (c) => {
      const v = [], m = mutedSamples(c), s = streamOf(c.p, true);
      if (c.samples.length < 20 || !c.duringTone) v.push(`${c.samples.length} samples, the stream ${c.duringTone ? "played" : "had ended"} — proved nothing`);
      if (!s) v.push(`the player never saw the media tone's stream — proved nothing: ${J(c.p?.streams)}`);
      else if (s.counts || s.mpris) v.push(`a Paused player's stream counted: ${J(s)}`);
      if (m.length) v.push(`auto-muted by a Paused player's stream (${m.length}/${c.samples.length} samples)`);
      return v;
    }),
    // the player's status flips while its stream plays: Paused → not muted, Playing → muted, Paused → unmuted again (the last step
    // pins today's choice, not a ruling: the docs/TODO.md item (owner) Auto-mute "Only mute for media players": a player Paused while its sound still plays)
    statusFlip: cell(async (c) => {
      await enable(c, true); const f = await start(c, "Paused"); c.s = [];
      tone(12000, MP);
      await sleep(1500); c.s.push(["a Paused player's stream: not muted", await muteNow(false)]);
      await f.set("Playing"); c.s.push(["the player starts Playing: muted", await waitFor(() => muteNow(true), 4000, 40)]);
      await f.set("Paused"); c.s.push(["the player pauses, its stream still playing: unmuted", await waitFor(() => muteNow(false), 6000, 50)]);
      c.s.push(["the stream played through all of it", tones.size > 0]);
    }, (c) => c.s.filter(([, ok]) => !ok).map(([what]) => `not: ${what}`)),
    // setting on, a Playing player and sound from an app that isn't it: not muted, and said so
    nonMedia: cell(async (c) => {
      await enable(c, true); await start(c, "Playing");
      tone(6000); const stop = sampler(c, 40); await sleep(3500);
      c.duringTone = tones.size > 0; c.p = await probe(); await stop();
    }, (c) => {
      const v = [], m = mutedSamples(c), s = streamOf(c.p, false);
      if (c.samples.length < 20 || !c.duringTone) v.push(`${c.samples.length} samples, the stream ${c.duringTone ? "played" : "had ended"} — proved nothing`);
      if (!s) v.push(`the player never saw the plain tone's stream — proved nothing: ${J(c.p?.streams)}`);
      else if (s.counts || s.mpris) v.push(`a non-media stream counted: ${J(s)}`);
      if (!(c.p?.mpris?.unmatched || []).includes(`mpris.unmatched:${MP}`)) v.push(`the Playing player isn't reported as having no stream: ${J(c.p?.mpris)}`);
      if (m.length) v.push(`auto-muted by a non-media stream (${m.length}/${c.samples.length} samples)`);
      return v;
    }),
    // setting off: the plain auto-mute, whatever the players say (a Paused one here)
    off: cell(async (c) => {
      await enable(c, false); await start(c, "Paused", false);
      const t0 = Date.now(); tone(3000);
      c.mutedMs = (await waitFor(() => muteNow(true), 4000, 40)) ? Date.now() - t0 : null;
      c.p = await probe();
      await waitFor(() => tones.size === 0, 5000, 50); const t1 = Date.now();
      c.unmutedMs = (await waitFor(() => muteNow(false), 6000, 50)) ? Date.now() - t1 : null;
    }, (c) => {
      const v = [];
      if (c.mutedMs == null) v.push("with the setting off, a non-media stream wasn't auto-muted (the plain behaviour)");
      if (c.p?.settings?.only_if_mpris !== false) v.push(`the player's only_if_mpris is ${J(c.p?.settings?.only_if_mpris)}, not false`);
      if (c.unmutedMs == null) v.push("the stream ended but the wallpaper stayed muted > 6 s");
      if (c.after.s.autoMuteOnlyIfMprisActive !== false) v.push("autoMuteOnlyIfMprisActive not saved off");
      return v;
    }),
    // the setting flipped while a non-media stream plays: on → unmuted at once, off → muted again
    live: cell(async (c) => {
      await enable(c, false); await start(c, "Paused", false);
      tone(12000); c.s = [];
      c.s.push(["setting off: the stream mutes", await waitFor(() => muteNow(true), 4000, 40)]);
      await flip(true);
      c.s.push(["flipped on while it plays: unmuted", await waitFor(() => muteNow(false), 3000, 40)]);
      c.seen = await seen(false); c.want = "Paused"; await sleep(1000);
      c.s.push(["on, the player read: still unmuted", await muteNow(false)]);
      await flip(false);
      c.s.push(["flipped off while it plays: muted again", await waitFor(() => muteNow(true), 3000, 40)]);
      c.s.push(["the stream played through all of it", tones.size > 0]);
    }, (c) => c.s.filter(([, ok]) => !ok).map(([what]) => `not: ${what}`)),
  };
};
