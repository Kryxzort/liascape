using System.Collections.Generic;

namespace Liascape.Models;

// One screen Liascape has seen, kept in `screens.json` (`Helpers/ScreensService.cs`) across replugs and restarts. A screen
// either follows All (`Follow`: it shows what All shows) or is own (its own wallpaper or playlist). `Id` is also its output
// group on liascape-player (`out:<c>.group`) and its program `prog:<Id>` while own.
// API: `POST /screens/{id}` takes any of its settable fields (Web/ScreenOps.cs Patch refuses the rest).
[Liascape.Web.ApiShape] public class ScreenSetup
{
    public string Id { get; set; } = "";
    // the user's name for it; default ScreenIdentity.DefaultName
    public string Name { get; set; } = "";
    // the monitor as last seen (identity: Player/ScreenIdentity.cs)
    public string Make { get; set; } = "";
    public string Model { get; set; } = "";
    public string Serial { get; set; } = "";
    public string Connector { get; set; } = "";
    public int Width { get; set; }
    public int Height { get; set; }
    // its size on the compositor's desktop, in X / Y's logical px (Width × Height over its scale)
    public int LogicalWidth { get; set; }
    public int LogicalHeight { get; set; }
    // false = "Don't use this screen": the compositor's own background stays there
    public bool Use { get; set; } = true;
    public bool Follow { get; set; } = true;
    // Liascape's arrangement (logical px): the carousel order, the All preview and one picture's parts, never the
    // compositor's layout
    public int X { get; set; }
    public int Y { get; set; }
    // dragged by the user: the compositor's position no longer overwrites X / Y
    public bool Arranged { get; set; }
    // "fill" | "fit" | null = the global VideoScale
    public string? Fit { get; set; }
    // null = the global value
    public int? FpsCap { get; set; }
    // how often its scenes are drawn, 0 = its refresh rate. A follower's too: the player holds each output to its own rate
    // (`out:<c>.scene_fps`), so the scene stays one source. Not while it shows part of one picture (ScreenRules.SceneFps)
    public int? SceneFps { get; set; }
    public int? Volume { get; set; }
    public double? Speed { get; set; }
    public bool Muted { get; set; }
    public bool AllowScenes { get; set; } = true;
    // what it plays while own (restore replays it)
    public LastSession? Session { get; set; }
}

// API: `POST /screens/all` takes its `keybinds`, `soundFrom`, `span` and `spanFit` (Web/ScreenOps.cs PatchAll).
[Liascape.Web.ApiShape] public class ScreensFile
{
    public List<ScreenSetup> Screens { get; set; } = [];
    // what a keybind or a CLI command without --screen acts on: "all" | "focused" (the screen with the focus, where the
    // compositor says: Helpers/FocusedOutput.cs) | "picked" (the carousel's selection)
    public string Keybinds { get; set; } = "all";
    // which screens are heard once they play different things, the first entry that applies: a screen's Id (only what it
    // shows), "all", "loudest" (Player/ScreenRules.cs SoundOrder keeps every screen in it)
    public List<string> SoundFrom { get; set; } = [];
    // "Show as one picture across the screens": All's picture across the screens following it (Player/ScreenSpan.cs)
    public bool Span { get; set; }
    // how that one picture fits them: "fill" | "fit" | "stretch" | null = the global VideoScale
    public string? SpanFit { get; set; }
    // the carousel's selection: "all" or a screen's Id
    public string Picked { get; set; } = "all";
    // the next new screen's Id is "s" + NextId
    public int NextId { get; set; } = 1;
}
