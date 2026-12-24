using System;
using System.Collections.Generic;
using System.Linq;
using Liascape.Scrapers;

namespace Liascape.Services;

// Browse's sources, one instance each for the backend's life, in the order of Browse's Sources section: a request names one by
// its index here (/browse, /detail, /download), a link import by its Name. A new source is one IBrowseSource and one line
// here; nothing else lists them.
public static class BrowseSources
{
    public static readonly IReadOnlyList<IBrowseSource> All =
    [
        new MotionBgsSource(), new MoewallsSource(), new DesktophutSource(),
        new WallpaperEngineService(), new SteamWorkshopService(),
        // a new source goes last: a request names a source by its index, and the ones before it keep theirs
        new WallhavenSource(),
    ];

    // the Workshop source: a preset's base scene takes the same details a /download of it would (Web/PresetDownloads.cs)
    public static SteamWorkshopService Workshop { get; } = All.OfType<SteamWorkshopService>().Single();

    // the wallpaper websites, whose page addresses a link import recognises (Helpers/LinkImport.cs)
    public static IEnumerable<WebSource> Web => All.OfType<WebSource>();

    // the source at a request's index, null = none
    public static IBrowseSource? At(int index) => index >= 0 && index < All.Count ? All[index] : null;

    // the index of the source of this name (IBrowseSource.Name), -1 = none
    public static int IndexOf(string name)
    {
        for (int i = 0; i < All.Count; i++) if (All[i].Name == name) return i;
        return -1;
    }
}
