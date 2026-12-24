namespace Liascape.Models;

// Browse's sort over all its sources at once (app/ui/src/store/browseMerge.ts merges their pages): Newest merges by date,
// Popular interleaves each source's own popular order over `Days` (the Workshop's trend periods, which Wallhaven's
// toplist ranges match). A source asks its own side for the order (Wallhaven), or the UI's filter carries it (the
// Workshop), or it has none and lists as it always does (the scraped sites, the local folder).
[Liascape.Web.ApiShape] public sealed record BrowseSort(string Kind = "newest", int Days = 7)
{
    public bool Popular => Kind == "popular";
}
