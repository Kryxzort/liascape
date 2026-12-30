using System.Collections.Generic;
using System.Text.Json.Serialization;
using Liascape.Models;

namespace Liascape.Web;

// What the WS events carry (EventBus.Broadcast): a record per event, named after it (`wallpaper-changed` → WallpaperChanged;
// an event with several forms has one per form, its name first), so app/ui/src/api/events.ts is checked against them at
// compile time (backend.check.ts). An event whose payload is also an HTTP answer sends that answer's own type;
// `library-item-changed` is EventBus.ItemChanged's, named by LibraryItem's own fields.
// A field with [JsonIgnore] is left out when it doesn't apply; any other null is sent as null. Pages tell the two apart
// (settings and library items are merged field by field). Guard: scripts/test-backend-api-shapes.sh
public static class Events
{
    // `Screen`: "all" (All's followers) or the screen with its own wallpaper; left out = every screen (a stop)
    [ApiShape] public sealed record WallpaperChanged(string? Path,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] string? Screen = null);
    [ApiShape] public sealed record SceneCrashed(string Path);
    [ApiShape] public sealed record SceneVramStopped(string Path, double UsedMib, double LimitMib, string Message);
    [ApiShape] public sealed record ScenesBlocked(string? Reason);
    [ApiShape] public sealed record VramHold(string? Message);
    [ApiShape] public sealed record PauseChanged(bool Paused);
    [ApiShape] public sealed record MuteChanged(bool Muted);
    // `Screen`: the screen whose own playlist it is; left out = All's
    [ApiShape] public sealed record ToggleLoopCurrent(bool Keep, string? Path, string? Message,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] string? Screen = null);
    // `Client`: the page that saved it (it skips its own echo); `Screen`: whose bar, "all" or a screen's id
    [ApiShape] public sealed record PlaylistChanged(string? Client,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] string? Screen = null);

    // `settings-changed`: AppSettings' own fields, which the page merges into its copy; `Client` as PlaylistChanged's
    [ApiShape] public sealed record SettingsChangedVolume(int Volume);
    [ApiShape] public sealed record SettingsChangedSources(Dictionary<string, bool> SourcesOn, string? Client);
    [ApiShape] public sealed record SettingsChangedFolders(List<WatchedFolder> WatchedFolders);

    [ApiShape] public sealed record LibrarySynced(int Count);
    // `Id`: the item's page URL. `Error`: a preset's base that couldn't be fetched (no page shows it: the preset's own
    // reason says it)
    [ApiShape] public sealed record DownloadProgress(string Id, double Value,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] string? Status = null,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] bool? Done = null,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] string? Error = null);
    // a Workshop download's step; `CooldownMs` while Steam's cooldown holds it, else null
    [ApiShape] public sealed record DownloadProgressWorkshop(string Id, double Value, string Status, long? CooldownMs);
    [ApiShape] public sealed record SubscribeProgress(string Id, double Value, string? Status, bool Done, string? Error, bool Skipped);
    [ApiShape] public sealed record UnsubProgress(int Done, int Total, string CurrentId);
    [ApiShape] public sealed record UnsubProgressEnd(int Done, int Total, string CurrentId, bool Finished, int OpenedInSteam, string? Message);
    [ApiShape] public sealed record UnsubProgressFailed(string Error, bool Finished);
    [ApiShape] public sealed record SceneLoudnessProgress(int Done, int Total, string CurrentId,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] bool? Finished = null,
        [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] bool? Cancelled = null);

    [ApiShape] public sealed record WorkshopFavorites(long Version, Helpers.WorkshopFavorites.Progress? Loading);
    [ApiShape] public sealed record SteamCooldown(long CooldownMs);
    [ApiShape] public sealed record SteamQr(string Png);
    [ApiShape] public sealed record SteamQrError(string Message);
    // `Kind`: email (`Hint` = the address's domain) | device | confirm; `Retry` = the last code was wrong
    [ApiShape] public sealed record SteamLoginCode(string Kind, string? Hint, bool Retry);
    [ApiShape] public sealed record SteamLoginError(string Message, bool RateLimited);
}
