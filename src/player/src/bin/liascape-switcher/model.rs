//! The switcher's state, apart from drawing: what the carousel lists, which item is picked, the search.
//! Pure, so its rules are unit-tested here.

use crate::data::{Item, Listing};

pub struct Model {
    pub items: Vec<Item>,
    /// How many of `items` typing searches (the library by recent).
    library: usize,
    /// The list as the backend made it (the playlist or the library, played ones to the left of what plays).
    base: Vec<usize>,
    /// The selection in `base`, kept while a search shows instead.
    base_sel: usize,
    /// What the carousel shows now: `base`, or the search's matches.
    pub shown: Vec<usize>,
    /// The picked one, an index into `shown`.
    pub sel: usize,
    pub query: String,
    /// What plays now (an index into `items`).
    pub current: Option<usize>,
}

impl Model {
    pub fn new(l: Listing) -> Model {
        let library = l.library.unwrap_or(l.items.len()).min(l.items.len());
        let sel = l.start.min(l.list.len().saturating_sub(1));
        Model {
            items: l.items,
            library,
            shown: l.list.clone(),
            base: l.list,
            base_sel: sel,
            sel,
            query: String::new(),
            current: l.current,
        }
    }

    /// The picked item, if the carousel shows any.
    pub fn picked(&self) -> Option<&Item> {
        self.shown.get(self.sel).map(|&i| &self.items[i])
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
        if self.query.is_empty() {
            self.base_sel = i;
        }
        true
    }

    /// Replace the query: the matches show from the best one, and an emptied query brings the list back where it was.
    /// Whether the query changed.
    pub fn set_query(&mut self, q: &str) -> bool {
        if q == self.query {
            return false;
        }
        self.query = q.to_string();
        let (shown, sel) = if q.trim().is_empty() {
            (self.base.clone(), self.base_sel)
        } else {
            (search(&self.items[..self.library], q), 0)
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
        Model::new(l)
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
    fn an_empty_list_has_nothing_picked() {
        let mut m = model(&[], &[], 0, 0);
        assert!(m.picked().is_none());
        assert!(!m.move_by(1));
    }
}
