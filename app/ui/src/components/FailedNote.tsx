import { AlertTriangle, RotateCw, X } from "lucide-react";
import { useStore } from "../store";
import { useLinger } from "../hooks/useLinger";
import { useMotion } from "./motion";

// how long a leaving card's failure stays mounted: its .2 s fade (index.css .dl-failed.out)
const OUT_MS = 220;
const stop = (e: React.MouseEvent) => e.stopPropagation();

// What couldn't be done with an item (store downloadFailed: a download, a subscribe, an unsubscribe, a removal, a Hide), on
// its Browse card over the picture, where the download's progress shows: two lines of the reason, Retry (the action that
// failed again; its icon alone on a low card) and a dismiss. The whole reason is in its tooltip and its sidebar (SideFailed). A
// click beside the buttons is the card's own. Guard: probe-libops notice:browseFail, notice:browseFailLow, notice:failOff
export function CardFailed({ failKey, text }: { failKey: string; text: string | null }) {
  const motion = useMotion();
  const { value, closing } = useLinger(text, OUT_MS, motion);
  if (value == null) return null;
  const st = useStore.getState;
  return (
    <div className={`dl-failed${closing ? " out" : ""}`} data-card-failed role="status" title={value} inert={closing}>
      <div className="dl-failed-in">
        <span className="dl-failed-text">{value}</span>
        <button className="dl-retry ico" data-retry aria-label="Retry" onClick={(e) => { stop(e); st().retryFailed(failKey); }} onDoubleClick={stop}><RotateCw size={13} /><span className="dl-retry-word">Retry</span></button>
      </div>
      <button className="dl-x" aria-label="Dismiss" onClick={(e) => { stop(e); st().dismissFailed(failKey); }} onDoubleClick={stop}><X size={14} /></button>
    </div>
  );
}

// The same failure in the item's sidebar on both tabs: the crash notice's block, the whole reason, Retry and a dismiss under it
export function SideFailed({ failKey, text, closing, arrive }: { failKey: string; text: string; closing: boolean; arrive: boolean }) {
  const st = useStore.getState;
  return (
    <div className={`side-crash side-failed${closing ? " leaving" : ""}${arrive ? " arrive" : ""}`} data-side-failed role="status">
      <span className="side-crash-ico"><AlertTriangle size={16} /></span>
      <span className="side-crash-text">{text}</span>
      <button className="mini ico side-crash-clear" data-retry disabled={closing} onClick={() => st().retryFailed(failKey)}><RotateCw size={13} />Retry</button>
      <button className="mini ico side-crash-clear" aria-label="Dismiss" disabled={closing} onClick={() => st().dismissFailed(failKey)}><X size={13} /></button>
    </div>
  );
}
