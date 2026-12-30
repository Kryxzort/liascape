---
paths:
  - "src/backend/Web/ServerHost.cs"
  - "src/backend/Web/ApiSecurity.cs"
  - "src/backend/Web/AppOps.cs"
  - "src/backend/Web/EventBus.cs"
  - "src/backend/Web/ActionForward.cs"
  - "src/backend/Web/SceneLoudnessOps.cs"
  - "src/backend/Web/PreviewBackfill.cs"
  - "src/backend/Helpers/ChildProcess.cs"
  - "src/backend/Helpers/FeatureHealth.cs"
  - "src/backend/Helpers/LibraryTiming.cs"
  - "src/backend/Helpers/Autostart.cs"
  - "src/backend/Helpers/TrayHelper.cs"
  - "src/tray/**"
  - "src/backend/Program.cs"
  - "src/backend/Web/LinkImportOps.cs"
  - "src/backend/Helpers/LinkImport.cs"
---

# Backend web API (`liascape-backend serve`)

`Web/` wraps the scrapers and helpers for the Electron/React UI. Kestrel binds a free `127.0.0.1` port P (or
`LIASCAPE_PORT`) for the API and P + 1 for media (`ApiSecurity.PickPorts`), writes `serve.token` then `serve.port` (P) to `~/.config/liascape/`. Endpoint list: read
`ServerHost.cs`. Why behind the choices here: `docs/decisions.md` § Backend/API.

## Security (`Web/ApiSecurity.cs`, the first middleware)
- Every request presents the token: header `X-Liascape-Token`, or `?token=` on a GET/HEAD only (img/video src, the WebSocket). Writes use the header. Exempt: `GET /health` and the static UI files.
- Write the token file 0600 (temp + rename) BEFORE `serve.port`; reuse a valid one across restarts so an open page keeps working. It stays beside `serve.port`, not in `$XDG_RUNTIME_DIR` (hermetic tests keep the session's runtime dir).
- `Host` must be `127.0.0.1:<port>` or `localhost:<port>` of the listener it reached (DNS rebinding) → else 403.
- A foreign `Origin` → 403. Allowed: the Vite dev origins only while this backend serves no UI (`LIASCAPE_UI_DIR` unset), plus `LIASCAPE_DEV_ORIGINS`. Never add `Access-Control-Allow-Origin: *` or `UseCors`.
- The media listener (P + 1) is its own origin with its own 6 browser connections, so slow media never queues an API call: it answers only token-carrying GETs of `/media` `/clip` `/img` `/anim` `/still` (anything else 404, no `/health`, no UI files, no WebSocket, no preflight). An `Origin` there must be the API's or an allowed dev origin, echoed back (the transition preview's `<video crossorigin>`); the media origin is foreign to the API. The API keeps serving the media routes for clients without the media port. Why: `docs/decisions.md` § "Serve media from a second listener". Guard: matrix `browse:mediaPool`.
- Local files (`/media`, `/clip`, `/anim`, `/still`, `/library/duration`, `/open` reveal, `/open/media`) only under the data dir, the caches and the `WorkshopFolder` (`ApiSecurity.MediaAllowed`); refuse `..`.
- Remote fetches (`/img`, remote `/anim` `/still`): http(s) only, every resolved address public, checked again at connect (`PublicOnlyHttp`; loopback only under `LIASCAPE_TEST_MEDIA_LOOPBACK=1`). No proxy. A host's addresses are looked up once a minute and shared (`ApiSecurity.Lookup`): the check and the connect read the same entry; never a lookup per request (each waits on the system resolver, 5 s per lost answer). Guard: `scripts/test-card-pictures.sh` "lookups".
- The shared `HttpClientProvider.Client` (the scrapers' pages, the sites' downloads, steamcommunity.com) takes the same check at every connect (`ApiSecurity.ConnectPublic`, no proxy): a site's redirect or DNS answer to this machine or the LAN is refused. Loopback only where a hermetic test's fake listens: the process's own `LIASCAPE_TEST_MEDIA_LOOPBACK=1` or `LIASCAPE_TEST_NO_NETWORK=1` (`HttpClientProvider.LoopbackForTests`); never a setting, a request or a page. Guard: scraper-selftest "shared client: …".
- An import from a link (`POST /library/link`, `/library/import-link`, `Web/LinkImportOps.cs`) fetches a file the user pasted only through `DownloadHelper.OpenLinkAsync` / `SaveLinkAsync`: http(s) only, no user info in the address, every address public (`LinkImport.AddressAllowed`; loopback only under `LIASCAPE_TEST_LINK_LOOPBACK=1`), checked up front and at every connect, each redirect followed by hand (http(s) only, no user info, at most 5), at most `LinkImport.MaxBytes` (4 GB; a Content-Length over it refused before the body, a longer body cut off), its first bytes its family's (`ApiSecurity.HeadIsMedia`) before it lands, nothing left behind on a refusal. Log the host only, never the address (a query can carry a token). Guard: `scripts/test-item-actions.sh` § link.
- `POST /open`: http(s) URLs, or `{path, reveal: true}` under `MediaAllowed`. Never a bare path, `file:` or a custom scheme; `steam://` only via `POST /steam/open-page` with a digits-only id.
- `POST /open/media {path}` (the sidebar preview in the user's own app) opens only what `ApiSecurity.OpenableMedia` passes: a video (`.mp4 .webm .mkv .mov .m4v .avi`) or a picture (`.png .jpg .jpeg .webp .gif`) by name, under `MediaAllowed`, its `realpath` re-checked against the roots' own realpaths, the watched folders' (`AppSettings.WatchedFolders`, read per call) and Steam's Workshop folders' (`WorkshopDownloader.SteamWorkshopRoots`: a `local/<id>` link can point into any Steam library; nothing else widens) (the resolved name in the same family), a regular file (opened `O_NONBLOCK`) whose first bytes are that family's (a video container's; a PNG / JPEG / WebP / GIF header) with no `[Desktop` group in its first 4 KiB; `xdg-open` gets that resolved path as its one argument. Anything else 403 — xdg-open runs a file it takes for a `.desktop`. Guard: `scripts/test-item-actions.sh`.
- Spawn processes with an argument list (`ArgumentList`), never by pasting values into an `sh -c` string or one command string.
- Run a tool that ends by itself (ffprobe, ffmpeg, pactl) through `ChildProcess.RunAsync` (`Helpers/ChildProcess.cs`), never a hand-made `Process.Start`: it has a time limit, and `serve`'s stop kills it with its children (`ClipStore.StopAll` → `ChildProcess.StopAll`). The stop reaches the caller as `OperationCanceledException`: never save it as the file's failure. Guard: `scripts/test-backend-stop.sh` "probe".
- Serve `/media` `/clip` `/img` `/anim` `/still`, and every answer of the media listener, with `Content-Security-Policy: sandbox; default-src 'none'`.
- Check after a security change: a private backend + curl — no token → 401, wrong `Host` → 403, foreign `Origin` → 403, `/media` outside → 403, `/img` to 127.0.0.1 / 192.168.x / 169.254.169.254 / `[::1]` → 403; on the media port an API route → 404, and on the API the media origin as `Origin` → 403.

## Endpoint conventions
- A body the UI reads or sends is a named type marked `[ApiShape]` (`src/backend/Web/ApiShapes.cs`), never an anonymous object: `liascape-backend api-shapes` writes those types (and the ones their fields name) to `app/ui/src/api/backend.gen.ts`, which the UI compiles against. After changing one, `bash scripts/test-backend-api-shapes.sh --write` and fix what the UI build names. A WS payload is a record in `src/backend/Web/Events.cs` named after its event, a changed library item `EventBus.ItemChanged` with `nameof(LibraryItem.X)`: a field that didn't change is left out, never null. Still anonymous: the plain `{error}` refusals (`docs/TODO.md` § Backend structure). Guard: `scripts/test-backend-api-shapes.sh`.
- Keep endpoints thin: logic goes in `AppOps` / `SteamOps` / helpers, not lambdas.
- A throwing endpoint still answers: the middleware after the guard logs `error: <METHOD> <path>: …` and returns JSON `{error}` 500 (`SteamCooldownException` → 429), keeping the CORS header. Drop an aborted request quietly.
- `SettingsService.Load()` per request; never cache settings (the CLI writes the file too).
- Never bind a whole `AppSettings` from a body: `POST /settings` is PATCH (`SettingsService.Patch`), `/playlist/state` merges (`JsonMerge.Over`), less the items trashed since (`AppOps.SaveSentState`). A bad value → 400 that saves nothing. `LastSession` and the Steam sign-in fields keep their saved values whatever the body says. Guard: `scripts/test-settings-merge.sh`.
- `/settings` applies the EFFECTIVE value (`override ?? global`) live, through `PlayerHelper.ApplyEffectiveLive`. A new setting must get its live path too.
- `POST /cache/clear {ids}` deletes only the regular files directly in each named category's folder (`AppOps.CacheCategories`, the folder its writer uses), never a symlink, a subfolder, a folder that is a link or a writer's file in progress (`Busy`); an unknown or empty id list → 400 that deletes nothing. Guard: `scripts/test-cache-clear.sh`.
- "Start with your desktop" (`Helpers/Autostart.cs` `Sync`: `/settings` on a change, `GET /autostart`, `serve`'s start) writes and removes only `$XDG_CONFIG_HOME/autostart/liascape.desktop`, and removes it only while it carries `X-Liascape-Autostart=true`; a compositor config is only searched, never written, and one that already runs `liascape restore` gets no entry. Ask `systemctl --user` only when the runtime dir has its own manager (`systemd/private`). Guard: `scripts/test-autostart.sh`.
- "Show a tray icon" (`Helpers/TrayHelper.cs` `Sync`: `/settings` on a change, `serve`'s start) starts `liascape-tray` (`src/tray/`) detached or SIGTERMs it; it outlives the backend like the player, one per user (an flock on `tray.lock`, read through libc: a .NET FileStream's own flock can't open a locked file). Never start it without an explicit `DBUS_SESSION_BUS_ADDRESS` (the fallback is the desktop's bus), and give every test backend a bus of its own or a dead one. Guard: `scripts/test-tray.sh`.
- `liascape-tray` is an API client like the UI (token, `Host`, `/events`): it re-reads `GET /tray` on the events that change its menu, never on a timer, and with no backend runs the CLI (`liascape <action>`, `apply <path>`, `play-playlist <name>`; its state from `tray-state`, read when the backend goes, the menu opens and after a click) and sleeps in an inotify read until `serve.port` is written. With no backend it also follows the player's own socket (`src/tray/src/player.rs`: `subscribe` to the wallpaper-change events and `player.user_paused` (the user's pause alone: never `player.paused`, which a cover hold also fires), one `tray-state` read per settled burst, nothing while a backend is connected; a socket read, or an inotify read of the socket's directory while no player runs: no timer, no polling). It ends with its session bus. A change only its menu shows broadcasts `tray-changed`. Guard: `scripts/test-tray.sh` (core: no wakeups in 4 s idle, connected to a player or not).
- A no-op `/settings` must stay cheap: run library-wide work off the request thread (`KickLoudnessBackfill`). Guard: `scripts/test-settings-latency.sh`.
- A slow `GET /library` logs one line with each step's time (`Helpers/LibraryTiming.cs`). A new step in the listing or in `WorkshopSubOps.MarkSubscribed` gets its own `Mark`; never an allocation per item. Guard: `scripts/test-library-facts.sh` § 11.
- `/next` `/prev` `/random` with nothing playable → 409 `{error}`, never 500.
- The volume keys move what `VolumeKeyTarget` says (`auto` / `item` / `global`); an item change broadcasts `library-item-changed`, a global one `settings-changed`.

## Session and playlist operations (`AppOps`)
- `PlayFrom` persists the playlist bar in its own order, not the play order.
- Removing the playing item from the bar keeps it playing; the rotation goes on from its place (the program's items, `LiascapePlayerProgram.SetItems` → the player's `Order::reorder`).
- Trash removes the items from the playlist too; Undo puts each back at its index. If one was on screen, incoming or parked (`LiascapePlayerMedia.ShownOrIncomingPaths`) a playlist plays on from the next surviving item, a single wallpaper stops.
- "Clear library" (`AppOps.ClearLibrary`) has no Undo and leaves the trash alone. As after a delete, the wallpapers leave every playlist bar, no later save puts them back and every page is told; what shows stays on as a single wallpaper, its rotation ended once no item is left. It leaves an empty index in each source folder it cleared (`LibraryStore.ClearIndex`; an item it couldn't delete keeps its entry), none in one that is missing or empty: without an index a source reads as away. Guard: `scripts/test-item-actions.sh` § clear library, § clear library, after a restart, adapter IT § "Clear library".
- A saved playlist loads (`AppOps.LoadPlaylist`) without what was deleted, before the backend's last start too (`LibraryStore.Removed`); what is only away stays. Guard: `scripts/test-item-actions.sh` § the bar, after a restart.
- A playlist Play / play-from with nothing playable (`PlayerHelper.LoadProgram` → null) answers its reason (`NoPlayableInPlaylist`), leaves what plays alone and saves neither a session nor the bar; a play-from's index names a path of the bar, sent as that path's index in the program's items (a set).
- A transition change reaches an armed switch from `/settings` (`AppOps.ApplySettingsToRotations`, the globals) and from the bar (`AppOps.ApplyToProgram`, the playlist's own), both through `PlayerProgram.ApplyChange`; what it does to that switch: `.claude/rules/backend/player-adapter.md` § Rotation.

## CLI forwarding (`Web/ActionForward.cs`)
- `liascape <action>` is one request a press: `serve.port` → `POST /action` with the token, sent by `scripts/liascape` itself (bash's `/dev/tcp`, before any .NET starts) and by `ActionForward` for the rest (`apply <path>`, a run without the launcher). It runs locally only when no backend took it: nothing listens, or the answer has no `X-Liascape-Backend` (every backend answer carries it, `ApiSecurity.Guard`); once a backend answered, or may have, it never runs again here (a 409 / 500 / a cut or missing answer is reported). The launcher sends only its `KEYBINDS` (= `AppOps.Actions`): `kill` and `restore` never wait on a running app. Never put a `/health` or any other round trip in front of it. Guard: `scripts/test-keybind-forward.sh`.
- `--screen <name|connector|focused|all>` (only `next`, `previous`, `random`, `toggle-loop-current`; any other command exits 2) is taken out of the words before they are joined and goes as `/action {name, screen}`; without it the backend applies the keybind reach (`/screens/all {keybinds}`, `Web/ScreenOps.cs` `ScreenTarget.Resolve`), so a forwarded press and a local run agree. Guard: adapter IT § "screens: --screen and the keybind reach".
- The focused screen (`{keybinds: "focused"}`, `--screen focused`) comes from the compositor's own socket (`Helpers/FocusedOutput.cs`: Hyprland, Sway; one 200 ms deadline, no `hyprctl` / `swaymsg`), asked only when that answer decides. The press names its session (`/action {session: {hyprland, sway}}`, from `scripts/liascape` and `ActionForward`): `serve`'s own environment may lack it or be an older session's. Not known, or a screen out of use: the rule means every screen, `--screen focused` is refused with why. `/screens` `knowsFocus` = a compositor here answers: the UI offers the choice only then. Tests use stand-in sockets in their own `XDG_RUNTIME_DIR`. Guard: player-selftest `FocusedOutputAssertions`, adapter IT § "screens: the focused screen", `scripts/test-keybind-forward.sh`.

## WebSocket events (`Web/EventBus.cs`, `/events`)
- Serialize sends per socket (concurrent `SendAsync` throws).
- Stopping closes every socket from our side (1001, through its send gate; cut after 1 s) and `HostOptions.ShutdownTimeout` (2 s) cuts any other open request: an open page never closes first, and Kestrel's graceful stop otherwise waits 30 s for it, past a service manager's stop timeout. Guard: `scripts/test-backend-stop.sh`.
- The event list is `grep -rho 'Broadcast("[a-z-]*"' src/backend`; the UI handles them in `app/ui/src/store/`. Reuse an existing event before adding one.
- `library-item-changed` and `settings-changed` carry only the changed fields; the UI merges them (every UI save posts its whole copy, so a missed merge reverts a backend change).
- `wallpaper-changed {path, screen}` is the only source of "what plays" for the UI (sent at B's effect start; `screen` = `"all"` or the screen with its own wallpaper it plays on).
- `screens-changed` carries the whole `GET /screens` view, sent only when it differs from the last one sent (`LiascapePlayerScreens.Announce`).
- A page re-reads everything on WS reopen (`store.resync()`); never rely on `library-synced` reaching an open page.

## Feature health (`GET /health/features`, `Helpers/FeatureHealth.cs`)
- Report every dependency that silently degrades a feature: `{id, label, ok (true|false|null), reason, affects (camelCase settings keys), inUse}`. Never spawn a player for it (the running player's `hello.health`, else `liascape-player health`, cached 30 s).
- Keep `Build(Inputs)` pure. Guards: self-test `FeatureHealthAssertions`, `--probe probe-health.js`.

## Scene loudness queue (`Web/SceneLoudnessOps.cs` + `Helpers/SceneLoudnessPlanner.cs`)
- One background `liascape-player scene-loudness` child at a time under `nice -n 19 ionice -c3`, `LD_LIBRARY_PATH` dropped, 600 s bound, never on a request thread, never touching playback.
- Store a result atomically (`SetMeta`) only when its child succeeded; cancel kills the child and drops the queue.

## Remote card previews (`/still`, `/anim` of a URL: `ServerHost.RemotePreview`)
- Download a remote preview once for both: `/still` makes its frame from its bytes as soon as they are in (the gif `/anim` serves is the same bytes trimmed, the trim run beside the still, never before it); a request asking while it downloads joins it, and the download stops when the last request waiting for it aborts (a page that dropped its list). Never one fetch per endpoint. A cached preview is served without the address check (nothing is fetched; it shows offline). Guard: `scripts/test-card-pictures.sh`.

## Preview backfill (`Web/PreviewBackfill.cs`)
- Every card's missing previews (what its preview orders would show) run as jobs on ClipStore's one worker and count in its "clips" operation; never a queue, a worker or a progress line of their own. Why: `docs/decisions.md` § "Play every on-screen video preview, each as a small clip".
- Start nothing while `RefreshHold` names a reason or a card waits (`ServerHost.CardWaits`, ClipStore's stand-ins); a failed file waits for its file to change. Guard: `scripts/test-preview-backfill.sh`.
- After a quit the queue's rest (the sweep's, the backfill's) goes to ONE detached `previews-worker` (`Web/PreviewWorker.cs`): started from `serve`'s stop and never waited for, at nice 19 and idle I/O, its own systemd scope only when `UserScope.KnownPrefix` already knows one; one owner of the queue at a time (the flock on `previews.lock`): `serve`'s worker makes nothing before it holds it (a worker asked to stop, after 10 s killed with its process group), a worker that stops ends every process it started first, `serve`'s stop ends every tool it runs whether or not it hands work off (`ClipStore.StopAll`: none starts after it), and no other process (a CLI run with no backend) ever owns it (`PreviewWorker.Claim`). Why: `docs/decisions.md` § "Keep making previews after Liascape quits, in a detached worker". Guard: `scripts/test-preview-backfill.sh` case 8, `scripts/test-backend-stop.sh` (libop, late).
