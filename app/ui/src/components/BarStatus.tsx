import { memo, useEffect, useState } from "react";
import { AlertTriangle } from "lucide-react";
import { EaseNumber } from "./EaseNumber";
import { usedScreens, useStore } from "../store";
import { STATUS_NARROW, useNarrow } from "../hooks/useTopbarCompact";
import { FADE_EXIT_MS, useMotion } from "./motion";
import { isSingle, opLabel, opsWords, useShownOps } from "./libraryOps";

// The Library's status line, in the playlist bar's head between its buttons and Play (the bar stays up while folded, so the
// line does too; other tabs say what they have to say beside its control: Notice.tsx). A message (setStatus: "Applied: …", an
// error, a step to take) shows over everything for its life. Else, while the library's background work runs: "Making Low
// previews 4 / 6 · +1 more" — the operation that started first; narrow, below STATUS_NARROW, the count alone, "4 / 6 +1". One
// item's work long enough to show (libraryOps.ts isSingle) is its words alone, "Unsubscribing…", narrow too. With the
// now-playing line to tell too, the words are a toggle between the two (two dots under them say which; the choice lasts while
// the work runs, then the now-playing line comes back). Else the now-playing line, else the Library's muted hint.
// The line always has the same flex room in the head, so nothing beside it moves when its words come or go; a change of
// what it says cross-fades in place (opacity only), a count eases in place (EaseNumber). The selection's count is one line
// whatever it counts: its words change at once, as a number under the user's own hand does (a selection box steps it many
// times a second, and each count fading out over the next piled up). Guard: probe-libops libops:status, libops:toggle,
// libops:combined, libops:single, bar:status:room, probe-select perf:drag.
type Line =
  | { kind: "status" | "playing" | "hint"; key: string; text: string; title?: string; hold?: string }
  | { kind: "op"; key: string; id: string; label: string; n: { done: number; total: number } | null; more: number; words: string; spoken: boolean };

// how long a replaced line stays to fade out (index.css .st-layer.out: .2 s)
const OUT_MS = 220;
// the Library's selection message (views/Library.tsx): "3 selected: 2 videos, 1 scene"
const SELECTION = /^\d+ selected: /;

// The low-VRAM hold's notice, leading the now-playing line as a pill in the notice look (index.css .st-hold: Settings'
// feature-health summary's edge and fill): the glyph and "Low VRAM", the glyph alone where the slot has no room for the
// words. The whole message (what's held, MB free and needed) is the line's tooltip and the pill's accessible name.
// Guard: probe-layout look:vramHold
function HoldNotice({ hold }: { hold: string }) {
  return (
    <span className="st-hold" role="img" aria-label={hold}>
      <AlertTriangle size={13} className="st-hold-ico" aria-hidden />
      <span className="st-hold-text" aria-hidden>Low VRAM</span>
    </span>
  );
}

// PERF: memo'd, and given the same line object while it says the same: work ticking behind a message renders no words
const LineView = memo(function LineView({ l, narrow, out }: { l: Line; narrow: boolean; out?: boolean }) {
  const cls = `st-layer${out ? " out" : ""}`;
  if (l.kind === "playing" && l.hold) {
    const rest = l.text.startsWith(l.hold) ? l.text.slice(l.hold.length).replace(/^ • /, "") : l.text;
    return (
      <span className={`${cls} st-held`} data-st="playing" title={l.title}>
        <HoldNotice hold={l.hold} />{rest && " "}{rest && <span className="st-held-rest">{rest}</span>}
      </span>
    );
  }
  if (l.kind !== "op") return <span className={`${cls}${l.kind === "hint" ? " muted-status" : ""}`} data-st={l.kind} title={l.title}>{l.text}</span>;
  // the words are the line's (LibraryOpsLine's progressbar names every operation): the slot shows, a reader needn't hear twice.
  // Only one item's work running has no line, so then the slot speaks. A tooltip gives what the short form hides
  return (
    <span className={`${cls} st-op`} data-st="op" data-op-id={l.id} aria-hidden={!l.spoken || undefined} title={narrow || l.more ? l.words : undefined}>
      {(!narrow || !l.n) && <span className="st-op-label">{l.label}</span>}
      {/* the count eases between the backend's steps (several a second): it never rolls each one. Guard: probe-libops
          text:opCount */}
      {l.n && <span className="st-op-n"><EaseNumber value={l.n.done} roll={false} /> / <EaseNumber value={l.n.total} roll={false} /></span>}
      {l.more > 0 && <span className="st-op-more">{narrow ? `+${l.more}` : `· +${l.more} more`}</span>}
    </span>
  );
});

export function BarStatus() {
  const status = useStore((s) => s.status);
  const isPlayingLine = useStore((s) => s.statusPlaying);
  const several = useStore((s) => usedScreens(s.screens).length > 1);
  const ops = useShownOps();
  const narrow = useNarrow(STATUS_NARROW);
  const motion = useMotion();
  const op = ops[0];
  const message: Line | null = status && !isPlayingLine ? { kind: "status", key: SELECTION.test(status) ? "s:selection" : `s:${status}`, text: status } : null;
  // the low-VRAM hold's notice leads the now-playing line (HoldNotice), under its own key so it comes and goes as a line does.
  // Below the narrowest one-row top bar even two lines can't hold it: the tooltip carries it whole
  const vramHold = useStore((s) => s.vramHold);
  const playing: Line | null = status && isPlayingLine
    // with several screens it names what each shows, which rarely fits: the tooltip has it whole
    ? { kind: "playing", key: vramHold ? "playing:hold" : "playing", text: status, title: vramHold ?? (several ? status : undefined), hold: vramHold ?? undefined } : null;
  const work: Line | null = op ? { kind: "op", key: `op:${op.id}`, id: op.id, label: isSingle(op) ? `${opLabel(op)}…` : opLabel(op), n: isSingle(op) ? null : { done: op.done, total: op.total }, more: ops.length - 1, words: opsWords(ops), spoken: ops.every(isSingle) } : null;
  // the user's pick between the work and the now-playing line, kept while the work runs
  const [showPlaying, setShowPlaying] = useState(false);
  if (showPlaying && !work) setShowPlaying(false);
  const toggle = !message && !!work && !!playing;
  const now: Line = message ?? (work && !(toggle && showPlaying) ? work : playing)
    ?? { kind: "hint", key: "hint", text: "Your downloaded wallpapers" };
  const flip = () => setShowPlaying((v) => !v);

  // the lines fading out: the last copy of each, replaced when what the slot says changed (not when a count stepped)
  const [last, setLast] = useState(now);
  const [gone, setGone] = useState<Line[]>([]);
  const line = JSON.stringify(now) === JSON.stringify(last) ? last : now;
  if (line !== last) {
    if (line.key !== last.key) setGone((g) => [...g.filter((x) => x.key !== line.key && x.key !== last.key), last]);
    setLast(line);
  }
  useEffect(() => {
    if (!gone.length) return;
    const t = setTimeout(() => setGone([]), motion ? OUT_MS : FADE_EXIT_MS);
    return () => clearTimeout(t);
  }, [gone, motion]);

  const kind = line.kind;
  return (
    <span className="status" data-status={kind}>
      {/* the same element whether it toggles or not: a change of type would remount the lines (and replay their fade) */}
      <span className={`st-wrap${toggle ? " st-toggle" : ""}`} role={toggle ? "button" : undefined} tabIndex={toggle ? 0 : undefined}
        aria-label={toggle ? (line?.kind === "op" ? "Show what's playing" : "Show the library's progress") : undefined}
        onClick={toggle ? flip : undefined}
        onKeyDown={toggle ? (e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); flip(); } } : undefined}>
        <span className="st-lines">
          {gone.filter((g) => g.key !== line?.key).map((g) => <LineView key={`out:${g.key}`} l={g} narrow={narrow} out />)}
          {line && <LineView key={`in:${line.key}`} l={line} narrow={narrow} />}
        </span>
        <span className="st-dots" data-on={line?.kind === "op" ? 0 : 1} aria-hidden><i /><i /></span>
      </span>
    </span>
  );
}
