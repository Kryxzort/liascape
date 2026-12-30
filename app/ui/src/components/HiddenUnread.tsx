import { useStore } from "../store";
import { useLinger } from "../hooks/useLinger";
import { useMotion } from "./motion";
import { NoMatch } from "./WorkshopFilterColumn";

const OFFER_OUT_MS = 200; // index.css .wf-none-more.leaving

// In a grid's place while the list of hidden wallpapers couldn't be read (store hiddenGate "failed"; the Library's and
// Browse's `text`): Retry and Show them all, and, only while the backend says that the file itself is damaged, starting over,
// with what that does said above its button. It stands under the first two, so its coming and going never moves them.
// Guard: probe-intro intro:hiddenDamaged
export function HiddenUnread({ text, leaving }: { text: string; leaving: boolean }) {
  const retry = useStore((s) => s.retryHidden), showAll = useStore((s) => s.showAllCards), startOver = useStore((s) => s.startHiddenOver);
  const note = useStore((s) => s.hiddenRetry), offer = useLinger(useStore((s) => s.hiddenDamaged), OFFER_OUT_MS, useMotion());
  return (
    <NoMatch kind="hiddenError" text={text} clear="Retry" onClear={() => void retry()} also={{ label: "Show them all", onClick: showAll }} note={note} leaving={leaving}>
      {offer.value && <div className={`wf-none-more${offer.closing ? " leaving" : ""}`} data-hidden-damaged>
        <span>The file that lists them is damaged. Starting over shows every wallpaper you hid again, in the Library and in Browse. The damaged file is kept beside {offer.value}, with the date and time in its name.</span>
        <button type="button" className="btn ghost" onClick={() => void startOver()}>Start over</button>
      </div>}
    </NoMatch>
  );
}
