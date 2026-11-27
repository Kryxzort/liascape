import { useStore } from "../store";
import { CooldownWords } from "./SteamCooldown";
import { DOWNLOAD_HELD, shortDownloadStatus } from "./downloadStatus";

// A download's step in words where its progress shows (Browse's card, the item sidebar's action area, the import dialog's
// link row). One Steam's cooldown holds says so in the cooldown notice's own words and countdown (SteamCooldown.tsx
// CooldownWords: the store's one end, which the event's `cooldownMs` also sets) inside the same progress look; the backend
// sends it again by itself when the cooldown ends (Helpers/SteamCooldownHold.cs), and its Cancel works meanwhile. `short`: a
// card's or a row's one-line words. Guard: probe-steam cool:dl, cool:dlOff
export function DownloadStep({ status, short = false }: { status: string | undefined; short?: boolean }) {
  const cooling = useStore((s) => s.steamCoolUntil > 0);
  if (status === DOWNLOAD_HELD)
    // the end reached the page before the backend's next step: Steam's turn now, not a stale count
    return cooling ? <span className="dl-held" data-dl-held><CooldownWords short={short} /></span> : <>Waiting for Steam…</>;
  return <>{short ? shortDownloadStatus(status) : status || "Downloading…"}</>;
}
