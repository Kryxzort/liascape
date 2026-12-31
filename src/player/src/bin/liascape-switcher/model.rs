//! The switcher's state, apart from drawing: which view shows (the strip, or the grid with its Playlist and Library
//! tabs), which playlist (Ctrl+Tab), what it lists, which item is picked, the search. Pure, so its rules are
//! unit-tested here.

use std::collections::HashSet;

use crate::data::{Item, Listing, Playlist};

/// The strip (the carousel it opens on) or the fullscreen grid (Down from the strip).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Strip,
    Grid,
}

/// The grid's two lists (Tab): the playlist in its timeline order, or the whole library by recent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Playlist,
    Library,
}

/// What an arrow did in the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Moved,
    Stayed,
    /// Up from the top row: back to the strip.
    ToStrip,
}

pub struct Model {
    pub items: Vec<Item>,
    /// How many of `items` typing searches (the library by recent).
    library: usize,
    /// What Ctrl+Tab steps through, the one the switcher opened on first.
    pub playlists: Vec<Playlist>,
    /// The playlist the strip and the grid's Playlist tab show (an index into `playlists`).
    pub pl: usize,
    pub view: View,
    pub tab: Tab,
    /// The items of `playlists[pl]`: the Library tab marks them, the Playlist tab's search keeps to them.
    marks: HashSet<usize>,
    /// What the view lists without a search (the playlist, or the library in the grid's Library tab).
    base: Vec<usize>,
    /// The selection in `base`, kept while a search shows instead.
    base_sel: usize,
    /// Where the strip stood when the grid opened: it comes back there when the grid's card isn't in the strip.
    strip_sel: usize,
    /// What the view shows now: `base`, or the search's matches.
    pub shown: Vec<usize>,
    /// The picked one, an index into `shown`.
    pub sel: usize,
    pub query: String,
    /// What plays now (an index into `items`).
    pub current: Option<usize>,
    /// The library is left out: which of it is hidden couldn't be read.
    hidden_unread: bool,
}

const HIDDEN_UNREAD: &str = "Liascape couldn't read which wallpapers you hid, so your library isn't listed here.";

impl Model {
    pub fn new(l: Listing) -> Model {
        let library = l.library.unwrap_or(l.items.len()).min(l.items.len());
        let mut playlists = l.playlists;
        if playlists.is_empty() {
            playlists.push(Playlist {
                name: None,
                mode: l.mode,
                list: l.list,
                start: l.start,
            });
        }
        let start = playlists[0].start;
        let mut m = Model {
            items: l.items,
            library,
            playlists,
            pl: 0,
            view: View::Strip,
            tab: Tab::Playlist,
            marks: HashSet::new(),
            base: Vec::new(),
            base_sel: 0,
            strip_sel: 0,
            shown: Vec::new(),
            sel: 0,
            query: String::new(),
            current: l.current,
            hidden_unread: l.hidden_unread,
        };
        m.rebuild(None, start);
        m
    }

    /// Whether a search shows instead of the list: only spaces search nothing, whatever reads the query.
    /// Guard: tests::a_search_of_only_spaces_is_no_search
    pub fn searching(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// The words over the strip: where its cards come from.
    pub fn header(&self) -> String {
        if self.searching() {
            return match self.shown.len() {
                0 => String::new(),
                1 => "Library · 1 match".to_string(),
                k => format!("Library · {k} matches"),
            };
        }
        match self.playlists[self.pl].mode.as_str() {
            "library" => "Library".to_string(),
            "shuffle" => format!("{} · shuffled", self.playlist_label()),
            _ => self.playlist_label(),
        }
    }

    /// The picked item, if the view shows any.
    pub fn picked(&self) -> Option<&Item> {
        self.shown.get(self.sel).map(|&i| &self.items[i])
    }

    /// The saved playlist Enter plays the picked one from: only a saved playlist's own card, picked in the strip or the
    /// Playlist tab (the bar's, and the Library tab's, play as they always did: `SwitcherOps.Pick`).
    pub fn pick_playlist(&self) -> Option<&str> {
        let item = *self.shown.get(self.sel)?;
        if self.pl == 0 || (self.view == View::Grid && self.tab == Tab::Library) || !self.marks.contains(&item) {
            return None;
        }
        self.playlists[self.pl].name.as_deref()
    }

    /// Whether `item` is in the playlist shown (the Library tab marks it).
    pub fn in_playlist(&self, item: usize) -> bool {
        self.marks.contains(&item)
    }

    /// The playlist's name for its tab and the strip's header: what it was saved as, else "Playlist" (the bar) or
    /// "Recent" (no bar: the library, played ones first).
    pub fn playlist_label(&self) -> String {
        let p = &self.playlists[self.pl];
        match (&p.name, p.mode.as_str()) {
            (Some(n), _) => n.clone(),
            (None, "library") => "Recent".to_string(),
            (None, _) => "Playlist".to_string(),
        }
    }

    /// Why no card shows, where the cards would be: in the grid, or (`grid` false) in the strip.
    /// Guard: tests::a_library_left_out_is_never_called_empty
    pub fn empty_words(&self, grid: bool) -> String {
        let q = self.query.trim();
        let playlist = grid && self.tab == Tab::Playlist;
        match (q.is_empty(), playlist) {
            // typing searches the library, in the Playlist tab too
            (false, _) | (true, false) if self.hidden_unread => HIDDEN_UNREAD.to_string(),
            (true, false) => "Your library is empty: add wallpapers in Liascape first.".to_string(),
            (true, true) => format!("{} is empty.", self.playlist_label()),
            (false, false) => format!("Nothing in your library matches “{q}”."),
            (false, true) => format!("Nothing in {} matches “{q}”.", self.playlist_label()),
        }
    }

    /// What to say beside the cards as it opens: the library's list holds only what plays, the rest left out.
    pub fn left_out(&self) -> Option<&'static str> {
        let cut = self.hidden_unread && self.playlists[self.pl].mode == "library";
        (cut && !self.shown.is_empty()).then_some(HIDDEN_UNREAD)
    }

    /// Move the selection by `d` (clamped at both ends): whether it moved.
    pub fn move_by(&mut self, d: i64) -> bool {
        if self.shown.is_empty() {
            return false;
        }
        let to = (self.sel as i64 + d).clamp(0, self.shown.len() as i64 - 1) as usize;
        self.select(to)
    }

    pub fn select(&mut self, i: usize) -> bool {
        if i >= self.shown.len() || i == self.sel {
            return false;
        }
        self.sel = i;
        if !self.searching() {
            self.base_sel = i;
        }
        true
    }

    /// An arrow in the grid of `cols` columns: left / right along the reading order (clamped at the ends), up / down a
    /// row; Up from the top row goes back to the strip, Down on the last row wraps to the top (a shorter last row:
    /// Down from above its end lands on its last card).
    /// Guard: tests::the_grid_moves_in_two_directions_and_wraps_from_the_last_row_to_the_top
    pub fn grid_move(&mut self, dx: i64, dy: i64, cols: usize) -> Step {
        let cols = cols.max(1);
        if dy < 0 && self.sel < cols {
            return Step::ToStrip;
        }
        let n = self.shown.len();
        if n == 0 {
            return Step::Stayed;
        }
        let to = if dy > 0 {
            if self.sel / cols == (n - 1) / cols {
                self.sel % cols
            } else {
                (self.sel + cols).min(n - 1)
            }
        } else if dy < 0 {
            self.sel - cols
        } else {
            (self.sel as i64 + dx).clamp(0, n as i64 - 1) as usize
        };
        if self.select(to) { Step::Moved } else { Step::Stayed }
    }

    /// Down from the strip: the grid of the same playlist on its Playlist tab, the same card picked. Whether it opened.
    pub fn open_grid(&mut self) -> bool {
        if self.view == View::Grid {
            return false;
        }
        let keep = self.picked_index();
        self.strip_sel = self.base_sel;
        self.view = View::Grid;
        self.tab = Tab::Playlist;
        self.rebuild(keep, self.strip_sel);
        true
    }

    /// Up from the grid's top row, or Esc: the strip again, on the grid's card when the strip has it, else where it
    /// stood. Whether it closed.
    pub fn close_grid(&mut self) -> bool {
        if self.view == View::Strip {
            return false;
        }
        let keep = self.picked_index();
        self.view = View::Strip;
        self.tab = Tab::Playlist;
        self.rebuild(keep, self.strip_sel);
        true
    }

    /// Tab / Shift+Tab in the grid: the other tab (two, so both ways reach it), the same card picked when the new list
    /// has it, else what plays (the library) or the playlist's start. Whether it switched.
    pub fn next_tab(&mut self) -> bool {
        if self.view != View::Grid {
            return false;
        }
        let keep = self.picked_index();
        let (tab, fallback) = match self.tab {
            Tab::Playlist => (Tab::Library, self.current.filter(|&c| c < self.library).unwrap_or(0)),
            Tab::Library => (Tab::Playlist, self.playlists[self.pl].start),
        };
        self.tab = tab;
        self.rebuild(keep, fallback);
        true
    }

    /// Ctrl+Tab (`d` 1) / Ctrl+Shift+Tab (−1), in the strip and the grid alike: the next playlist, round, opening on its
    /// start; the Library tab keeps its list and card, only its marks follow. Whether it switched.
    pub fn next_playlist(&mut self, d: i64) -> bool {
        let n = self.playlists.len() as i64;
        if n < 2 {
            return false;
        }
        let strip = self.playlists[self.pl].list.get(self.strip_sel).copied();
        self.pl = (self.pl as i64 + d).rem_euclid(n) as usize;
        // where the strip stands under the grid is a place in the old list: its card's in the new one, else the start
        // (Guard: tests::the_strip_under_the_library_tab_follows_the_playlist)
        let new = &self.playlists[self.pl];
        self.strip_sel = strip.and_then(|c| new.list.iter().position(|&i| i == c)).unwrap_or(new.start);
        if self.view == View::Grid && self.tab == Tab::Library {
            let keep = self.picked_index();
            self.rebuild(keep, self.base_sel);
        } else {
            let keep = self.picked_index();
            self.rebuild(keep, self.playlists[self.pl].start);
        }
        true
    }

    /// Whether a key or a click left the view, tab, playlist, list, pick and query as they were (`place`: view, tab and
    /// playlist before; `before`: `shown`, `sel` and `query` before). Guard: tests::a_key_that_changes_nothing_is_seen_as_nothing
    pub fn unchanged(&self, place: (View, Tab, usize), before: &(Vec<usize>, usize, String)) -> bool {
        place == (self.view, self.tab, self.pl)
            && self.sel == before.1
            && self.shown == before.0
            && self.query == before.2
    }

    fn picked_index(&self) -> Option<usize> {
        self.shown.get(self.sel).copied()
    }

    /// The list the view shows, and the selection in it: `keep` (an item) where the new list has it, else `fallback`
    /// (a place in the new list; the search's best match while one shows).
    fn rebuild(&mut self, keep: Option<usize>, fallback: usize) {
        self.marks = self.playlists[self.pl].list.iter().copied().collect();
        self.base = if self.view == View::Grid && self.tab == Tab::Library {
            (0..self.library).collect()
        } else {
            self.playlists[self.pl].list.clone()
        };
        let found = |list: &[usize]| keep.and_then(|k| list.iter().position(|&i| i == k));
        self.base_sel = found(self.base.as_slice()).unwrap_or(fallback).min(self.base.len().saturating_sub(1));
        if !self.searching() {
            self.shown = self.base.clone();
            self.sel = self.base_sel;
        } else {
            self.shown = self.matches(&self.query);
            self.sel = found(self.shown.as_slice()).unwrap_or(0).min(self.shown.len().saturating_sub(1));
        }
    }

    /// What the query finds here: the library's matches (`search`), only the playlist's own in the grid's Playlist tab.
    fn matches(&self, q: &str) -> Vec<usize> {
        let found = search(&self.items[..self.library], q);
        if self.view == View::Grid && self.tab == Tab::Playlist {
            found.into_iter().filter(|i| self.marks.contains(i)).collect()
        } else {
            found
        }
    }

    /// Replace the query: the matches show from the best one, and an emptied query brings the list back where it was.
    /// Whether the query changed.
    pub fn set_query(&mut self, q: &str) -> bool {
        if q == self.query {
            return false;
        }
        self.query = q.to_string();
        let (shown, sel) = if self.searching() {
            (self.matches(q), 0)
        } else {
            (self.base.clone(), self.base_sel)
        };
        self.shown = shown;
        self.sel = sel.min(self.shown.len().saturating_sub(1));
        true
    }

    pub fn type_text(&mut self, s: &str) -> bool {
        let room = MAX_QUERY.saturating_sub(self.query.chars().count());
        let q = format!(
            "{}{}",
            self.query,
            s.chars().filter(|c| !c.is_control()).take(room).collect::<String>()
        );
        self.set_query(&q)
    }

    /// An input method's `delete_surrounding_text`: `bytes` of the query before its end (the caret is always there).
    /// A count that lands inside a character cuts less, never part of one.
    pub fn delete_before(&mut self, bytes: usize) -> bool {
        let mut cut = self.query.len().saturating_sub(bytes);
        while !self.query.is_char_boundary(cut) {
            cut += 1;
        }
        let q = self.query[..cut].to_string();
        self.set_query(&q)
    }

    pub fn backspace(&mut self) -> bool {
        let mut q = self.query.clone();
        q.pop();
        self.set_query(&q)
    }

    /// Ctrl+Backspace: the last word and the spaces after it.
    pub fn delete_word(&mut self) -> bool {
        let t = self.query.trim_end();
        // after the whole space: a wide one (U+3000) is three bytes
        // (Guard: tests::ctrl_backspace_cuts_after_a_wide_space)
        let cut = t
            .char_indices()
            .rfind(|&(_, c)| c.is_whitespace())
            .map(|(i, c)| i + c.len_utf8())
            .unwrap_or(0);
        let q = self.query[..cut].to_string();
        self.set_query(&q)
    }
}

/// Keys pressed once the window has the keyboard but before its list is in: kept in their order and done as it opens, so
/// Right and Enter pressed from habit play the card they mean, never the one it opens on, and no first letter is lost.
/// Guard: tests::keys_pressed_before_it_opens_are_done_as_it_opens
pub struct Early<K>(Vec<K>);

impl<K> Default for Early<K> {
    fn default() -> Early<K> {
        Early(Vec::new())
    }
}

impl<K> Early<K> {
    /// As many as a search takes, at most.
    pub fn keep(&mut self, key: K) {
        if self.0.len() < MAX_QUERY {
            self.0.push(key);
        }
    }

    /// It opens: the keys kept, in order, each once.
    pub fn opened(&mut self) -> Vec<K> {
        std::mem::take(&mut self.0)
    }
}

/// The longest query, in characters: longer than any title, and it keeps a held key from growing the search box's text
/// (laid out on the loop at every key) without end. Guard: tests::typing_stops_at_the_query_limit
pub const MAX_QUERY: usize = 200;

/// What typing finds: the items whose title holds the query (any case) or whose Workshop id does, as the Library's
/// search matches. Ranked: a title that starts with it, then a word of the title that does, then anywhere in the
/// title, then the Workshop id; each rank in the corpus's own order (the library by recent).
pub fn search(items: &[Item], q: &str) -> Vec<usize> {
    let q = q.trim().to_lowercase();
    if q.is_empty() {
        return (0..items.len()).collect();
    }
    let mut ranked: Vec<(u8, usize)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, it)| {
            let t = it.title.to_lowercase();
            let rank = if t.starts_with(&q) {
                0
            } else if t
                .match_indices(&q)
                .any(|(at, _)| t[..at].ends_with(|c: char| !c.is_alphanumeric()))
            {
                1
            } else if t.contains(&q) {
                2
            } else if it.workshop_id.as_deref().is_some_and(|w| w.contains(&q)) {
                3
            } else {
                return None;
            };
            Some((rank, i))
        })
        .collect();
    ranked.sort();
    ranked.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{Item, Preview};

    #[test]
    fn keys_pressed_before_it_opens_are_done_as_it_opens() {
        let mut early = Early::default();
        early.keep("Right");
        early.keep("Return");
        assert_eq!(early.opened(), vec!["Right", "Return"], "both, in order");
        assert!(early.opened().is_empty(), "once");
        for _ in 0..1000 {
            early.keep("x");
        }
        assert_eq!(early.opened().len(), MAX_QUERY);
    }

    #[test]
    fn ctrl_backspace_cuts_after_a_wide_space() {
        // an ideographic space is three bytes: the cut goes after all of it, never inside
        let mut m = model(&["a"], &[0], 0, 1);
        m.set_query("rain\u{3000}forest");
        m.delete_word();
        assert_eq!(m.query, "rain\u{3000}");
        m.delete_word();
        assert_eq!(m.query, "");
    }

    #[test]
    fn an_input_method_deletes_whole_characters_before_the_end() {
        let mut m = model(&["a"], &[0], 0, 1);
        m.set_query("a日本");
        // "本" is three bytes: a count that ends inside it cuts none of it
        assert!(!m.delete_before(2));
        assert_eq!(m.query, "a日本");
        assert!(m.delete_before(3));
        assert_eq!(m.query, "a日");
        assert!(m.delete_before(100), "more than there is empties it");
        assert_eq!(m.query, "");
        assert!(!m.delete_before(1));
    }

    #[test]
    fn typing_stops_at_the_query_limit() {
        // a held key repeats into the query: it stops at the limit (no title is longer), so laying the box out stays
        // cheap however long the key is held
        let mut m = model(&["a"], &[0], 0, 1);
        for _ in 0..1000 {
            m.type_text("é");
        }
        assert_eq!(m.query.chars().count(), MAX_QUERY);
        assert!(!m.type_text("x"), "past the limit a key changes nothing");
    }

    fn item(title: &str, wid: Option<&str>) -> Item {
        Item {
            path: format!("/{title}"),
            title: title.into(),
            scene: false,
            workshop_id: wid.map(Into::into),
            preview: Preview::default(),
        }
    }

    fn model(titles: &[&str], list: &[usize], start: usize, library: usize) -> Model {
        let mut l: Listing = crate::data::parse(include_str!("testdata/listing.json")).unwrap();
        l.items = titles.iter().map(|t| item(t, None)).collect();
        l.list = list.to_vec();
        l.start = start;
        l.library = Some(library);
        l.current = None;
        l.playlists = Vec::new();
        Model::new(l)
    }

    /// `n` items "t0".."t{n-1}", the first `library` of them the library; `lists`: (name, list, start) per playlist.
    fn model_pl(n: usize, library: usize, lists: &[(Option<&str>, &[usize], usize)]) -> Model {
        let titles: Vec<String> = (0..n).map(|i| format!("t{i}")).collect();
        let mut m = model(&titles.iter().map(String::as_str).collect::<Vec<_>>(), lists[0].1, lists[0].2, library);
        m.playlists = lists
            .iter()
            .map(|&(name, list, start)| Playlist {
                name: name.map(Into::into),
                mode: "sequential".into(),
                list: list.to_vec(),
                start,
            })
            .collect();
        m.rebuild(None, lists[0].2);
        m
    }

    fn titles(m: &Model) -> Vec<&str> {
        m.shown.iter().map(|&i| m.items[i].title.as_str()).collect()
    }

    #[test]
    fn search_ranks_title_start_then_word_start_then_anywhere_then_the_workshop_id() {
        let items = vec![
            item("Night city rain", None),
            item("Rainy window", None),
            item("Terrain flyover", Some("1")),
            item("Ocean", Some("3rain9")),
            item("Rain", None),
            item("Forest", None),
        ];
        assert_eq!(search(&items, "rain"), vec![1, 4, 0, 2, 3]);
        assert_eq!(search(&items, "  RAIN "), vec![1, 4, 0, 2, 3], "trimmed, any case");
        assert_eq!(search(&items, "zzz"), Vec::<usize>::new());
    }

    #[test]
    fn moving_clamps_at_both_ends() {
        let mut m = model(&["a", "b", "c"], &[2, 0, 1], 1, 3);
        assert_eq!(m.picked().unwrap().title, "a");
        assert!(m.move_by(5));
        assert_eq!(m.sel, 2);
        assert!(!m.move_by(1), "already at the end");
        assert!(m.move_by(-9));
        assert_eq!(m.sel, 0);
        assert_eq!(m.picked().unwrap().title, "c");
    }

    #[test]
    fn a_search_shows_its_matches_from_the_best_and_clearing_it_brings_the_list_back() {
        let mut m = model(&["Rain", "Forest", "Rainforest", "Desert"], &[3, 1, 0], 2, 4);
        assert!(m.move_by(-1));
        assert_eq!(m.sel, 1);
        assert!(m.type_text("for"));
        assert_eq!(m.shown, vec![1, 2], "Forest starts with it, Rainforest holds it");
        assert_eq!(m.sel, 0);
        assert!(m.type_text("e"));
        assert_eq!(m.shown, vec![1, 2], "the same two");
        assert!(m.backspace());
        assert_eq!(m.query, "for");
        m.move_by(1);
        assert_eq!(m.picked().unwrap().title, "Rainforest");
        assert!(m.delete_word());
        assert_eq!(m.query, "");
        assert_eq!(m.shown, vec![3, 1, 0], "the list again");
        assert_eq!(m.sel, 1, "where it was before the search");
    }

    #[test]
    fn a_search_of_only_spaces_is_no_search() {
        let mut m = model(&["Rain", "Forest", "Rainforest", "Desert"], &[3, 1, 0], 0, 4);
        m.playlists[0].mode = "sequential".into();
        assert!(m.type_text(" "));
        assert_eq!((m.shown.clone(), m.header().as_str()), (vec![3, 1, 0], "Playlist"), "the list, under its own name");
        // the card moved to meanwhile is the list's: it stays once the space is gone
        assert!(m.move_by(1));
        assert!(m.backspace());
        assert_eq!((m.query.as_str(), m.picked().unwrap().title.as_str()), ("", "Forest"));
        m.type_text(" rain");
        assert_eq!((m.shown.clone(), m.header().as_str()), (vec![0, 2], "Library · 2 matches"));
    }

    #[test]
    fn the_search_never_lists_what_is_only_in_the_playlist() {
        // items 0-1 are the library, item 2 a playlist item the library hides
        let mut m = model(&["Snow", "Sand", "Snowfall"], &[2, 0], 0, 2);
        m.type_text("snow");
        assert_eq!(m.shown, vec![0]);
    }

    #[test]
    fn typed_control_characters_are_dropped() {
        let mut m = model(&["a"], &[0], 0, 1);
        m.type_text("x\u{8}\ny");
        assert_eq!(m.query, "xy");
    }

    #[test]
    fn a_library_left_out_is_never_called_empty() {
        let mut m = model(&[], &[], 0, 0);
        assert!(m.empty_words(false).contains("is empty") && m.left_out().is_none());
        m.type_text("rain");
        assert!(m.empty_words(false).contains("matches “rain”"));
        m.hidden_unread = true;
        assert_eq!(m.empty_words(false), HIDDEN_UNREAD, "a search finds nothing because nothing was searched");
        m.set_query("");
        assert_eq!(m.empty_words(false), HIDDEN_UNREAD);
        assert!(m.left_out().is_none(), "said once, where the cards would be");

        let mut m = model(&["Playing"], &[0], 0, 0);
        m.playlists[0].mode = "library".into();
        assert!(m.left_out().is_none());
        m.hidden_unread = true;
        assert_eq!(m.left_out(), Some(HIDDEN_UNREAD), "only what plays shows: why the rest doesn't");
        m.playlists[0].mode = "sequential".into();
        assert!(m.left_out().is_none(), "a playlist's list is whole");
    }

    #[test]
    fn an_empty_list_has_nothing_picked() {
        let mut m = model(&[], &[], 0, 0);
        assert!(m.picked().is_none());
        assert!(!m.move_by(1));
    }

    #[test]
    fn down_opens_the_grid_on_the_same_card_and_up_from_the_top_row_goes_back() {
        let mut m = model_pl(10, 10, &[(None, &[4, 5, 6, 7, 8, 9], 2)]);
        assert_eq!(m.picked().unwrap().title, "t6", "the strip opens on the playlist's start");
        m.move_by(1);
        assert!(m.open_grid());
        assert_eq!((m.view, m.tab), (View::Grid, Tab::Playlist));
        assert_eq!(titles(&m), vec!["t4", "t5", "t6", "t7", "t8", "t9"], "the playlist in its own order");
        assert_eq!(m.picked().unwrap().title, "t7", "the strip's card");
        assert!(!m.open_grid(), "already open");
        assert_eq!(m.grid_move(0, 1, 4), Step::Moved);
        assert_eq!(m.picked().unwrap().title, "t9", "a shorter last row: its last card");
        assert_eq!(m.grid_move(0, -1, 4), Step::Moved);
        assert_eq!(m.picked().unwrap().title, "t5");
        assert_eq!(m.grid_move(0, -1, 4), Step::ToStrip, "Up from the top row");
        assert!(m.close_grid());
        assert_eq!(m.view, View::Strip);
        assert_eq!(m.picked().unwrap().title, "t5", "the strip on the grid's card");
        assert!(!m.close_grid(), "already the strip");
    }

    #[test]
    fn the_grid_moves_in_two_directions_and_wraps_from_the_last_row_to_the_top() {
        let list: Vec<usize> = (0..10).collect();
        let mut m = model_pl(10, 10, &[(None, &list, 0)]);
        m.open_grid();
        // 4 columns: rows 0-3, 4-7, 8-9
        assert_eq!(m.grid_move(1, 0, 4), Step::Moved);
        assert_eq!(m.sel, 1);
        assert_eq!(m.grid_move(-5, 0, 4), Step::Moved, "left clamps at the first");
        assert_eq!(m.sel, 0);
        assert_eq!(m.grid_move(-1, 0, 4), Step::Stayed);
        m.select(3);
        assert_eq!(m.grid_move(1, 0, 4), Step::Moved, "right goes on to the next row's first");
        assert_eq!(m.sel, 4);
        assert_eq!(m.grid_move(0, 1, 4), Step::Moved);
        assert_eq!(m.sel, 8);
        assert_eq!(m.grid_move(0, 1, 4), Step::Moved, "Down on the last row wraps to the top");
        assert_eq!(m.sel, 0);
        m.select(9);
        assert_eq!(m.grid_move(0, 1, 4), Step::Moved);
        assert_eq!(m.sel, 1, "the same column");
        assert_eq!(m.grid_move(9, 0, 4), Step::Moved, "right clamps at the last");
        assert_eq!(m.sel, 9);
        // one short row: Down stays, Up goes back to the strip
        let mut m = model_pl(3, 3, &[(None, &[0, 1, 2], 1)]);
        m.open_grid();
        assert_eq!(m.grid_move(0, 1, 4), Step::Stayed);
        assert_eq!(m.grid_move(0, -1, 4), Step::ToStrip);
    }

    #[test]
    fn an_empty_grid_still_goes_back_up() {
        let mut m = model_pl(0, 0, &[(None, &[], 0)]);
        m.open_grid();
        assert_eq!(m.grid_move(0, 1, 4), Step::Stayed);
        assert_eq!(m.grid_move(1, 0, 4), Step::Stayed);
        assert_eq!(m.grid_move(0, -1, 4), Step::ToStrip);
    }

    #[test]
    fn tab_shows_the_library_by_recent_and_marks_the_playlist_and_back() {
        // the library is items 0-5 by recent; item 6 is only in the playlist (hidden in the Library)
        let mut m = model_pl(7, 6, &[(None, &[6, 3, 1], 1)]);
        m.current = Some(2);
        assert!(!m.next_tab(), "the strip has no tabs");
        m.open_grid();
        assert!(m.next_tab());
        assert_eq!(m.tab, Tab::Library);
        assert_eq!(titles(&m), vec!["t0", "t1", "t2", "t3", "t4", "t5"]);
        assert_eq!(m.picked().unwrap().title, "t3", "the same card");
        let marked: Vec<usize> = m.shown.iter().copied().filter(|&i| m.in_playlist(i)).collect();
        assert_eq!(marked, vec![1, 3], "the playlist's cards are marked");
        assert!(m.next_tab());
        assert_eq!(m.tab, Tab::Playlist);
        assert_eq!(m.picked().unwrap().title, "t3");
        // a card the playlist doesn't hold: back on the playlist's start; the library's falls back on what plays
        m.select(0);
        assert_eq!(m.picked().unwrap().title, "t6");
        m.next_tab();
        assert_eq!(m.picked().unwrap().title, "t2", "t6 isn't in the library: what plays");
        m.select(4);
        m.next_tab();
        assert_eq!(m.picked().unwrap().title, "t3", "t4 isn't in the playlist: its start");
    }

    #[test]
    fn ctrl_tab_steps_through_the_playlists_round_in_the_strip_and_the_grid() {
        let mut m = model_pl(
            6,
            6,
            &[(Some("Bar"), &[0, 1, 2], 2), (Some("Alpha"), &[3, 4], 1), (Some("Beta"), &[5], 0)],
        );
        assert_eq!(m.playlist_label(), "Bar");
        assert!(m.next_playlist(1));
        assert_eq!((m.pl, titles(&m)), (1, vec!["t3", "t4"]));
        assert_eq!(m.picked().unwrap().title, "t4", "its start");
        assert!(m.next_playlist(1));
        assert!(m.next_playlist(1));
        assert_eq!(m.pl, 0, "round");
        assert!(m.next_playlist(-1));
        assert_eq!(m.playlist_label(), "Beta", "Ctrl+Shift+Tab goes back");
        m.open_grid();
        assert!(m.next_playlist(1));
        assert_eq!((m.view, titles(&m)), (View::Grid, vec!["t0", "t1", "t2"]));
        // the Library tab keeps its list and its card; the marks follow the playlist
        m.next_tab();
        m.select(4);
        assert!(m.next_playlist(1));
        assert_eq!((m.tab, m.sel), (Tab::Library, 4));
        assert!(m.in_playlist(4) && !m.in_playlist(0));
        // one playlist: nothing to step to
        let mut one = model_pl(2, 2, &[(None, &[0, 1], 0)]);
        assert!(!one.next_playlist(1));
    }

    #[test]
    fn switching_playlists_keeps_the_card_both_hold() {
        let mut m = model_pl(
            6,
            6,
            &[(Some("Bar"), &[0, 1, 2], 0), (Some("Alpha"), &[3, 4, 5], 0), (Some("Beta"), &[5, 4, 0], 2)],
        );
        // in the strip: Bar's t2 is not in Alpha, so Alpha opens on its start
        m.select(2);
        assert!(m.next_playlist(1));
        assert_eq!(m.picked().unwrap().title, "t3", "not in the new playlist: its start");
        // t4 is in both Alpha and Beta: it stays picked, at Beta's own place for it (not Beta's start, t0)
        m.select(1);
        assert!(m.next_playlist(1));
        assert_eq!((m.pl, m.picked().unwrap().title.as_str(), m.sel), (2, "t4", 1), "the card both hold stays");
        // the same in the grid's Playlist tab, going back
        m.open_grid();
        m.select(0);
        assert_eq!(m.picked().unwrap().title, "t5");
        assert!(m.next_playlist(-1));
        assert_eq!((m.pl, m.picked().unwrap().title.as_str(), m.sel), (1, "t5", 2));
    }

    #[test]
    fn the_strip_under_the_library_tab_follows_the_playlist() {
        let lists: &[(Option<&str>, &[usize], usize)] = &[
            (Some("Bar"), &[0, 1, 2, 3], 0),
            (Some("Alpha"), &[4, 5, 6, 7], 1),
            (Some("Beta"), &[7, 3, 6], 0),
        ];
        // the strip on Bar's t3, then the grid's Library tab on t8, which no playlist holds
        let library = || {
            let mut m = model_pl(9, 9, lists);
            m.select(3);
            m.open_grid();
            m.next_tab();
            m.select(8);
            m
        };
        let back = |mut m: Model| {
            m.close_grid();
            (m.playlist_label(), m.picked().unwrap().title.clone())
        };
        assert_eq!(back(library()), ("Bar".into(), "t3".into()), "no switch: where it stood");
        let mut m = library();
        m.next_playlist(1);
        assert_eq!(back(m), ("Alpha".into(), "t5".into()), "Alpha doesn't hold t3: its start");
        let mut m = library();
        m.next_playlist(-1);
        assert_eq!(back(m), ("Beta".into(), "t3".into()), "Beta holds the strip's card");
    }

    #[test]
    fn a_key_that_changes_nothing_is_seen_as_nothing() {
        let mut m = model_pl(4, 4, &[(None, &[0, 1, 2], 1)]);
        let at = |m: &Model| ((m.view, m.tab, m.pl), (m.shown.clone(), m.sel, m.query.clone()));
        let (place, before) = at(&m);
        assert!(m.unchanged(place, &before));
        m.move_by(-5);
        assert!(!m.unchanged(place, &before), "the pick moved to the first");
        let (place, before) = at(&m);
        m.move_by(-5);
        assert!(m.unchanged(place, &before), "already at the first: a no-op key");
        m.open_grid();
        assert!(!m.unchanged(place, &before), "the view changed");
        let (place, before) = at(&m);
        m.type_text("t");
        assert!(!m.unchanged(place, &before), "the query changed");
    }

    #[test]
    fn typing_in_the_playlist_tab_finds_its_own_cards_and_the_library_tab_all() {
        let mut m = model_pl(6, 6, &[(None, &[1, 4], 0)]);
        m.items[1].title = "Rain city".into();
        m.items[2].title = "Rainforest".into();
        m.items[4].title = "Night rain".into();
        m.type_text("rain");
        assert_eq!(titles(&m), vec!["Rain city", "Rainforest", "Night rain"], "the strip searches the library");
        m.open_grid();
        assert_eq!(titles(&m), vec!["Rain city", "Night rain"], "the Playlist tab: the playlist's own");
        m.grid_move(1, 0, 4);
        m.next_tab();
        assert_eq!(titles(&m), vec!["Rain city", "Rainforest", "Night rain"], "the Library tab: all");
        assert_eq!(m.picked().unwrap().title, "Night rain", "the same card");
        m.set_query("");
        assert_eq!(m.shown, vec![0, 1, 2, 3, 4, 5], "the library again");
    }

    #[test]
    fn enter_names_a_saved_playlist_only_from_its_own_cards() {
        let mut m = model_pl(4, 4, &[(Some("Bar"), &[0, 1], 0), (Some("Alpha"), &[2, 3], 0)]);
        assert_eq!(m.pick_playlist(), None, "the bar's card: the bar's own pick");
        m.next_playlist(1);
        assert_eq!(m.pick_playlist(), Some("Alpha"));
        m.type_text("t0");
        assert_eq!(m.pick_playlist(), None, "a search in the strip finds the library's card, not Alpha's");
        m.set_query("");
        m.open_grid();
        assert_eq!(m.pick_playlist(), Some("Alpha"), "the Playlist tab");
        m.next_tab();
        assert_eq!(m.pick_playlist(), None, "the Library tab plays the card alone");
    }
}
