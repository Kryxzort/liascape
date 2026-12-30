import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode, type RefObject, type SyntheticEvent } from "react";
import { createPortal } from "react-dom";
import type { ScreenView, ScreensView } from "../api/client";
import { screenPopShown, usedScreens, useStore } from "../store";
import { useLinger } from "../hooks/useLinger";
import { useSmoothScroll } from "../hooks/useSmoothScroll";
import { GlobalRow, SpeedRow, VolumeRow } from "./GlobalRow";
import { MuteButton } from "./MuteButton";
import { dropRepeats } from "./dropRepeats";
import { useMotion } from "./motion";
import { Notice } from "./Notice";
import { NumInput } from "./NumInput";
import { OrderList } from "./OrderList";
import { ScreenMap } from "./ScreenMap";
import { Segmented } from "./Segmented";
import { Select } from "./Select";
import { SwapText } from "./SwapText";

// how long a closing popover stays mounted (index.css .screen-pop.closing: .16 s)
const OUT_MS = 180;
const EDGE = 8, W = 384; // off the window's edges; its width (index.css .screen-pop)

// how one picture across the screens can fit them
const SPAN_FITS = [{ value: "fill", label: "Fill" }, { value: "fit", label: "Fit" }, { value: "stretch", label: "Stretch" }];

// what it was opened for: a screen's id or "all", and whether there were several screens to tell apart then. Kept while it is
// open, so a screen coming or going swaps no rows under the pointer
export type PopoverAt = { target: string; several: boolean };

// The settings behind the top bar's screen chip (ScreenCarousel.tsx): one screen's own (its name, playlist, fit, sound, speed,
// frame rate, scenes, whether it is used), or the rules on All (who follows it, the keybinds, the sound, one picture across
// the screens, the arrangement). Every row acts at once through the store's patchScreen, which keeps what is still to be
// saved with the screen it was made on (store/screenEdits.ts), so closing this, or opening another, loses nothing. A screen
// following All shares its picture's source, so its volume, speed and frame rate are All's: those rows rest, saying why,
// until it has its own; its fit and scene frame rate rest while it shows part of one picture. With one screen
// there is no All to speak of: those rows and the playlist show only once it has its own, and a connected screen that isn't used
// can be used again from here. It hangs under the chip, over a clear backdrop whose click closes it, as Escape does (focus back
// on the chip). Guard: probe-screens screens:pop:*, screens:all:*, screens:span:*, screens:map:*
export function ScreenPopover({ at, chip, onClose }: { at: PopoverAt | null; chip: RefObject<HTMLButtonElement | null>; onClose: () => void }) {
  const motion = useMotion();
  const { value, closing } = useLinger(at, OUT_MS, motion);
  const screens = useStore((s) => s.screens);
  const notify = useStore((s) => s.notify);
  const pop = useRef<HTMLDivElement>(null), scroll = useRef<HTMLDivElement>(null);
  const smooth = useSmoothScroll(scroll);
  const open = at != null;
  const [spot, setSpot] = useState({ left: EDGE, top: 60 });
  useLayoutEffect(() => {
    if (!open) return;
    const place = () => {
      const r = chip.current?.getBoundingClientRect();
      if (r) setSpot({ left: Math.max(EDGE, Math.min(innerWidth - W - EDGE, r.left + r.width / 2 - W / 2)), top: r.bottom + EDGE });
    };
    place(); // opened by the user's own click: one read
    addEventListener("resize", place);
    return () => removeEventListener("resize", place);
  }, [open, chip]);
  useEffect(() => {
    if (!open) return;
    notify("screen", ""); pop.current?.focus({ preventScroll: true });
    screenPopShown(true);
    return () => screenPopShown(false);
  }, [open, notify]);

  const leave = () => { onClose(); chip.current?.focus({ preventScroll: true }); };
  // The control pressed may go or rest with the focus on it (Global, Follow All, a list's option), and the focus falls to the
  // page, where no key reaches these settings: Escape still closes them, any other key brings the focus back in.
  // Guard: probe-screens screens:pop:focusLost
  useEffect(() => {
    if (!open) return;
    const onLost = (e: globalThis.KeyboardEvent) => {
      if (e.target !== document.body || document.querySelector(".sel-pop")) return;
      if (e.key === "Escape") { e.preventDefault(); e.stopImmediatePropagation(); leave(); } else pop.current?.focus({ preventScroll: true });
    };
    addEventListener("keydown", onLost, true);
    return () => removeEventListener("keydown", onLost, true);
  });

  const s = value && value.target !== "all" ? screens?.screens.find((x) => x.id === value.target) : undefined;
  if (!value || !screens || (value.target !== "all" && !s)) return null;
  const stop = (e: SyntheticEvent) => e.stopPropagation();
  const onKey = (e: KeyboardEvent) => {
    // an open dropdown's own Escape (Select.tsx listens on the window)
    if (e.key === "Escape" && document.querySelector(".sel-pop")) return;
    e.stopPropagation();
    if (e.key === "Escape") { e.preventDefault(); leave(); return; }
    if (e.key !== "Tab" || !pop.current) return;
    // Tab goes round inside: the page behind is under the backdrop
    const els = [...pop.current.querySelectorAll<HTMLElement>("button, input")].filter((x) => x.tabIndex >= 0 && !x.matches(":disabled") && x.checkVisibility({ visibilityProperty: true }));
    const to = e.shiftKey ? els.at(-1) : els[0], end = e.shiftKey ? els[0] : els.at(-1), here = document.activeElement;
    if (to && (here === end || here === pop.current)) { e.preventDefault(); to.focus(); }
  };
  return createPortal(
    <div style={{ display: "contents" }} onClick={stop} onPointerDown={stop} onContextMenu={stop} onWheel={stop} onKeyDown={onKey}>
      {!closing && <div className="sel-backdrop" data-screen-pop-back onClick={() => { dropRepeats(); onClose(); }} onContextMenu={(e) => { e.preventDefault(); onClose(); }} />}
      <div ref={pop} className={`screen-pop${closing ? " closing" : ""}`} role="dialog" aria-label={`${s?.name ?? "All screens"} settings`} tabIndex={-1}
        inert={closing} data-screen-pop={value.target} style={{ left: spot.left, top: spot.top, maxHeight: `calc(100vh - ${spot.top + EDGE}px)` }}>
        <div className="screen-pop-scroll" ref={smooth}>
          {s ? <OneScreen key={s.id} s={s} v={screens} several={value.several} /> : <AllScreens v={screens} />}
        </div>
        <Notice slot="screen" />
      </div>
    </div>, document.body);
}

function PopRow({ name, hint, reason, toggle, wide, row, children }: {
  name: string; hint?: ReactNode; reason?: string; row: string; children: ReactNode;
  toggle?: boolean; // a checkbox alone: the row is its label
  wide?: boolean; // the control under the name, as wide as the row
}) {
  const Tag = toggle ? "label" : "div";
  return (
    <Tag className={`srow${toggle ? " toggle" : ""}${wide ? " wide" : ""}${reason ? " disabled" : ""}`} data-side-row={row} title={reason}>
      <span className="slabel"><span className="slabel-row">{name}</span>{hint && <span className="shint">{hint}</span>}</span>
      <span className="sctl">{children}</span>
    </Tag>
  );
}

function NameField({ s }: { s: ScreenView }) {
  const patch = useStore((st) => st.patchScreen);
  const [draft, setDraft] = useState<string | null>(null); // while typing
  const typed = useRef<string | null>(null); // the same, read by the blur a closing popover causes
  const put = (v: string | null) => { typed.current = v; setDraft(v); };
  const save = () => {
    const v = typed.current?.trim();
    put(null);
    if (v && v !== s.name) patch(s.id, { name: v });
  };
  return <input className="text" aria-label="Name" maxLength={40} spellCheck={false} value={draft ?? s.name} onChange={(e) => put(e.target.value)} onBlur={save}
    onKeyDown={(e) => { if (e.key === "Enter") save();
      // while typing it only takes the name back: the settings stay
      else if (e.key === "Escape" && typed.current !== null) { e.stopPropagation(); put(null); } }} />;
}

const FOLLOW = "all", OWN = "own", NAMED = "list:"; // the Playlist row's values

function OneScreen({ s, v, several }: { s: ScreenView; v: ScreensView; several: boolean }) {
  const patch = useStore((st) => st.patchScreen), play = useStore((st) => st.playOnScreen);
  const volume = useStore((st) => (st.settings?.volume as number) ?? 100), speed = useStore((st) => (st.settings?.speed as number) ?? 1);
  const cap = useStore((st) => (st.settings?.videoFpsCap as number) ?? 0), noAudio = useStore((st) => !!st.settings?.noAudio);
  const sceneFps = useStore((st) => (st.settings?.sceneFps as number) ?? 15);
  const scenesOn = useStore((st) => !!st.settings?.allowScenes);
  const allFit = useStore((st) => (st.settings?.videoScale as string) ?? "fill"); // one picture's, while it has none of its own
  const names = useStore((st) => st.playlistNames);
  // the saved playlist its bar has, known while that bar is the one shown
  const list = useStore((st) => (st.barOf === s.id && st.playlistName && st.playlistNames.includes(st.playlistName) ? st.playlistName : null));
  const own = !s.follows, used = usedScreens(v);
  const reason = own ? undefined : `${s.name} follows All, so its sound, speed and frame rate are All's. Give it its own wallpaper to set them here.`;
  // the player holds each screen to its own rate, so a follower can have one; the parts of one picture can't differ
  const rateRests = s.part ? `${s.name} shows part of one picture, so its scene frame rate is All's.` : s.allowScenes ? undefined : `${s.name} plays no scenes`;
  const muted = noAudio || (own && s.muted);
  const id = s.id;
  const heard = s.heard ? undefined : used.find((x) => x.heard);
  const lastUsed = s.use && used.length < 2 ? `${s.name} is the last screen in use` : undefined;
  const others = v.screens.filter((x) => x.connected && x.id !== id);
  // as it opened: whether not using it is a choice (or one to take back), and the others to use again
  const [[more, idle]] = useState(() => [others.length > 0 || !s.use, others.filter((x) => !x.use).map((x) => x.id)] as const);
  return (
    <>
      <div className="screen-pop-head">{s.connector}{s.width > 0 && <span> · {s.width}×{s.height}</span>}</div>
      <PopRow name="Name" row="name"><NameField s={s} /></PopRow>
      {(several || own) && (
        <PopRow name="Playlist" row="playlist" reason={s.use ? undefined : `${s.name} isn't in use`}>
          <Select ariaLabel="Playlist" align="right" disabled={!s.use} value={s.follows ? FOLLOW : list ? NAMED + list : OWN}
            options={[{ value: FOLLOW, label: "Follow All" }, { value: OWN, label: "Its own playlist" }, ...names.map((n) => ({ value: NAMED + n, label: n }))]}
            onChange={(to) => { if (to !== FOLLOW) void play(id, to === OWN ? null : to.slice(NAMED.length)); else if (own) patch(id, { follow: true }); }} />
        </PopRow>
      )}
      <PopRow name="Fit" row="fit" reason={s.part ? `${s.name} shows part of one picture, so its fit is All's.` : undefined}>
        <Segmented<string> label="Fit" disabled={!!s.part} value={s.part ? v.spanFit ?? allFit : s.fit ?? "global"} onChange={(f) => patch(id, { fit: f === "global" ? null : f })}
          options={s.part ? SPAN_FITS : [{ value: "global", label: "Global" }, { value: "fill", label: "Fill" }, { value: "fit", label: "Fit" }]} />
      </PopRow>
      {(several || own) && <>
        <VolumeRow value={own ? s.volume ?? volume : volume} own={own && s.volume != null} reason={reason ?? (noAudio ? "Wallpapers are muted in Settings" : undefined)} off={muted}
          silent={own && !muted && heard ? `Only what ${heard.name} shows is heard. All screens' Sound from changes that.` : undefined}
          onChange={(n) => patch(id, { volume: n }, "drag")} onReset={() => patch(id, { volume: null })}
          extra={<MuteButton muted={muted} what={s.name} disabled={!own || noAudio} onToggle={() => patch(id, { muted: !s.muted })} />} />
        <SpeedRow value={own ? s.speed ?? speed : speed} own={own && s.speed != null} reason={reason}
          onChange={(n) => patch(id, { speed: n }, "drag")} onReset={() => patch(id, { speed: null })} />
        <GlobalRow name="Frame rate cap" row="fpsCap" own={own && s.fpsCap != null} reason={reason} onReset={() => patch(id, { fpsCap: null })}>
          <NumInput aria-label="Frame rate cap" title={own ? "0 means no cap" : undefined} min={0} max={480} disabled={!own} value={own ? s.fpsCap ?? cap : cap}
            onChange={(n) => patch(id, { fpsCap: n }, "step")} />
        </GlobalRow>
      </>}
      {scenesOn && (
        <GlobalRow name="Scene frame rate" row="sceneFps" own={!rateRests && s.sceneFps != null} reason={rateRests} onReset={() => patch(id, { sceneFps: null })}>
          <NumInput aria-label="Scene frame rate" title={rateRests ? undefined : `0 follows ${s.name}'s refresh rate`} min={0} max={480} disabled={!!rateRests}
            value={rateRests ? sceneFps : s.sceneFps ?? sceneFps} onChange={(n) => patch(id, { sceneFps: n }, "step")} />
        </GlobalRow>
      )}
      <PopRow name="Scenes on this screen" row="scenes" toggle reason={scenesOn ? undefined : "Play scenes is off in Settings"}
        hint={several && <SwapText value={own ? "off, its playlist skips them" : s.allowScenes ? `off, All plays none while ${s.name} follows it` : `All plays no scenes while ${s.name} follows it`} />}>
        <input type="checkbox" checked={s.allowScenes} disabled={!scenesOn} onChange={(e) => patch(id, { allowScenes: e.target.checked })} />
      </PopRow>
      {more && (
        <PopRow name="Don't use this screen" row="dontUse" toggle reason={lastUsed}
          hint={<SwapText value={used.length ? "your desktop's own background shows there" : "no screen in use is connected, so it shows anyway"} />}>
          <input type="checkbox" checked={!s.use} disabled={!!lastUsed} onChange={(e) => patch(id, { use: !e.target.checked })} />
        </PopRow>
      )}
      {!several && idle.map((x) => others.find((o) => o.id === x)).map((o) => o && <Follower key={o.id} s={o} />)}
    </>
  );
}

// a screen's line under All: whether it follows, and the way back to All (or into use)
function Follower({ s }: { s: ScreenView }) {
  const patch = useStore((st) => st.patchScreen);
  const state = !s.connected ? "Not connected" : !s.use ? "Not in use" : s.follows ? "Follows All" : "Has its own";
  const act = !s.connected || (s.use && s.follows) ? null : s.use ? "Follow All" : "Use it";
  const [last, setLast] = useState(act);
  if (act && act !== last) setLast(act); // its words stay while it fades out
  return (
    <div className="srow" data-side-row="screen" data-follower={s.id}>
      <span className="slabel"><span className="slabel-row">{s.name}</span><span className="shint"><SwapText value={state} /></span></span>
      <span className="sctl"><button className="mini screen-pop-act" data-off={act ? undefined : ""} disabled={!act}
        onClick={() => patch(s.id, s.use ? { follow: true } : { use: true })}>{last ?? "Follow All"}</button></span>
    </div>
  );
}

function AllScreens({ v }: { v: ScreensView }) {
  const patch = useStore((st) => st.patchScreen);
  const fit = useStore((st) => (st.settings?.videoScale as string) ?? "fill");
  const sharing = usedScreens(v).filter((x) => x.follows).length;
  // every connected screen, and one that left while this is open
  const [seen, setSeen] = useState<string[]>([]);
  // offered where the compositor says which screen has the focus (Hyprland, Sway); chosen before, it stays while this is open
  const [chosen] = useState(v.keybinds === "focused");
  const focus = v.knowsFocus || chosen || v.keybinds === "focused";
  const news = v.screens.filter((x) => x.connected && !seen.includes(x.id)).map((x) => x.id);
  if (news.length) setSeen([...seen, ...news]);
  return (
    <>
      <div className="screen-pop-head">All screens</div>
      {v.screens.filter((x) => x.connected || seen.includes(x.id)).map((x) => <Follower key={x.id} s={x} />)}
      <PopRow name="Keybinds act on" row="keybinds" wide hint={chosen && !v.knowsFocus ? "your desktop doesn't say which screen has the focus, so they act on all" : undefined}>
        <Segmented<string> fill label="Keybinds act on" value={v.keybinds} onChange={(k) => patch("all", { keybinds: k })}
          options={[{ value: "all", label: "All screens" }, { value: "picked", label: focus ? "Picked here" : "The screen picked here" }, ...(focus ? [{ value: "focused", label: "Focused screen" }] : [])]} />
      </PopRow>
      <PopRow name="Sound from" row="sound" wide hint="the first with sound, once screens show different wallpapers">
        <OrderList label="Sound from" order={v.soundFrom} onChange={(o) => patch("all", { soundFrom: o })}
          endAt={v.soundFrom.find((e) => e === "all" || e === "loudest")}
          items={v.soundFrom.map((e) => {
            const x = v.screens.find((o) => o.id === e), off = !!x && !(x.connected && x.use), now = v.soundBy === e;
            return { id: e, label: x ? `Only ${x.name}` : e === "all" ? "All screens" : "Loudest", off, now,
              note: now ? "heard now" : !off ? "" : x.connected ? "not in use" : "not connected" };
          })} />
      </PopRow>
      <PopRow name="Show as one picture across the screens" row="span" toggle hint={<SwapText value={sharing > 1 ? "each shows its part, arranged as below" : "once two screens follow All"} />}>
        <input type="checkbox" checked={v.span} onChange={(e) => patch("all", { span: e.target.checked })} />
      </PopRow>
      <PopRow name="Fit" row="spanFit" reason={v.span ? undefined : "Show one picture across the screens to choose its fit"}>
        <Segmented<string> label="Fit of the one picture" disabled={!v.span} value={v.spanFit ?? fit} onChange={(f) => patch("all", { spanFit: f })} options={SPAN_FITS} />
      </PopRow>
      <PopRow name="Arrange" row="arrange" wide hint="drag a screen to where it stands. Your desktop's own layout stays as it is.">
        <ScreenMap screens={v.screens} />
      </PopRow>
    </>
  );
}
