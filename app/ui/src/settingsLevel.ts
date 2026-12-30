// Settings levels (docs/decisions.md § "Use four settings levels, Standard by default, and never reset a hidden value"): how much of
// Settings shows. `settingsLevel` is an ordinary saved setting the backend never reads; each level shows its own rows and
// every row of the levels below it. A hidden row keeps its value and keeps working (.claude/rules/ui/state-and-api.md § Settings page).
// The picker sits in the top bar beside the tabs while Settings is open (App.tsx).
import type { SettingKey } from "./api/client";
import type { DefaultedKey } from "./store";

export type Level = "basic" | "standard" | "advanced" | "expert";
export const LEVELS: Level[] = ["basic", "standard", "advanced", "expert"];
export const LEVEL_LABEL: Record<Level, string> = { basic: "Basic", standard: "Standard", advanced: "Advanced", expert: "Expert" };
export const levelOf = (v: unknown): Level => (LEVELS as string[]).includes(v as string) ? (v as Level) : "standard";
export const rank = (l: Level) => LEVELS.indexOf(l);

// The level each setting's row lives at, by settings key (a row without a key passes its own `lv`). Also what the
// "hidden but changed" note at the top of Settings counts.
// Every key here has a default in SETTINGS_DEFAULTS (the `satisfies`): without one its value always counts as changed.
// `noAudio` has no row of its own: its mute chip sits in the Volume row, so it stays at `volume`'s level.
export const LEVEL_OF_KEY: { [K in SettingKey]?: Level } = {
  // basic
  volume: "basic", noAudio: "basic", normalizeAudio: "basic", autoMute: "basic", pauseWhenCovered: "basic",
  globalSwitchWhenVideoEnds: "basic", globalIntervalSeconds: "basic", globalTransitionEnabled: "basic",
  videoScale: "basic", cardSize: "basic", thumbnailAspect: "basic", morphs: "basic", allowScenes: "basic",
  startWithDesktop: "basic", showTrayIcon: "basic",
  // standard
  speed: "standard", autoMuteOnlyIfMprisActive: "standard",
  globalMaxPlaySeconds: "standard", globalSeparateSceneTiming: "standard", globalSwitchScenesAfterSeconds: "standard",
  globalPlaylistStart: "standard", autoAddLibraryToPlaylist: "standard",
  videoFpsCap: "standard", sceneFps: "standard", autoThrottleScenes: "standard", vramLowMode: "standard",
  glows: "standard", videoPreviewQuality: "standard", liveWallpaperBehindAllTabs: "standard",
  switcherBackground: "standard", switcherBlurPx: "standard", switcherDim: "standard",
  autoAddWeWallpapersToLibrary: "standard",
  // advanced
  normalizeTargetLufs: "advanced", autoMuteDelayMs: "advanced", autoUnmuteDelayMs: "advanced", autoMuteMinLevelDb: "advanced",
  stayPausedWhenSwitching: "advanced", hwDec: "advanced", limitVramPerScene: "advanced", sceneVramLimitMib: "advanced", sceneSpareWorker: "advanced",
  textShadow: "advanced", previewOnHover: "advanced", previewNotHovered: "advanced", gifPreviewsAsVideo: "advanced",
  copyFilesInsteadOfSymlinking: "advanced",
  transitionMethod: "advanced", volumeKeyTarget: "advanced",
  // expert
  disableCache: "expert", demuxerMaxMib: "expert", demuxerMaxBackMib: "expert", sceneVramStopShows: "expert",
  rotateWhileParked: "expert", debugMode: "expert", debugOverlay: "expert",
} satisfies { [K in DefaultedKey]?: Level };
