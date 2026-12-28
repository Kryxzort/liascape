import { Segmented } from "./Segmented";
import { Select } from "./Select";
import { SwapText } from "./SwapText";
import type { PlaceOption } from "./itemPlace";

// The item sidebar's choice for a wallpaper's own volume, speed and scene properties: the same on every screen, or set per
// screen, and then the picker of the screen being edited (ItemSide.tsx). Moving the picker changes what the rows show,
// never a value. Guard: probe-screens screens:item:*
export function PerScreenChoice({ on, onChange }: { on: boolean; onChange: (on: boolean) => void }) {
  return (
    <div className="side-per-screen" data-side-row="perScreen">
      <Segmented<string> fill label="These settings" value={on ? "each" : "same"} onChange={(v) => onChange(v === "each")}
        options={[{ value: "same", label: "Same everywhere" }, { value: "each", label: "Set per screen" }]} />
    </div>
  );
}

// `followers`: the screens All stands for. The line under it says what the picked one is, always one line: picking moves nothing
export function PlacePicker({ place, options, followers, closing, onPick }: {
  place: string; options: PlaceOption[]; followers: string[]; closing: boolean; onPick: (place: string) => void;
}) {
  const names = followers.length > 2 ? `${followers.slice(0, -1).join(", ")} and ${followers[followers.length - 1]}` : followers.join(" and ");
  const who = place !== "all" ? "Has its own wallpaper" : !names ? "No screen follows it now" : `${names} ${followers.length > 1 ? "follow" : "follows"} it`;
  return (
    <div className={`srow side-place${closing ? " leaving" : ""}`} data-side-row="place">
      <div className="slabel"><span className="slabel-row">Screen</span></div>
      <div className="sctl"><Select ariaLabel="Screen" align="right" value={place} options={options} disabled={closing} onChange={onPick} /></div>
      <span className="shint side-place-who" title={who}><SwapText value={options.find((o) => o.value === place)?.away ?? who} /></span>
    </div>
  );
}
