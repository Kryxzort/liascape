//! The search box's input method (zwp_text_input_v3): the compositor's IME types into it, so a Japanese, Chinese or
//! Korean title can be searched for. [`TextState`] is the protocol's double-buffered state, pure and unit-tested; the
//! rest binds the protocol and hands what an IME did to the model and the drawing (`app.rs`).
//!
//! The IME grabs the keyboard in the compositor (zwp_input_method_v2): a key it consumes never reaches `wl_keyboard`,
//! so nothing here filters keys, and one it forwards arrives as an ordinary key for the xkbcommon path. Without the
//! protocol the switcher is exactly what it was.
//! Guard: scripts/test-switcher.sh § drive "an input method"; the unit tests below.

use std::ops::Range;

use sctk::dispatch2::Dispatch2;
use sctk::reexports::client::protocol::{wl_seat::WlSeat, wl_surface::WlSurface};
use sctk::reexports::client::{Connection, Proxy, QueueHandle};
use sctk::reexports::protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use sctk::reexports::protocols::wp::text_input::zv3::client::zwp_text_input_v3::{
    self, ChangeCause, ContentHint, ContentPurpose, ZwpTextInputV3,
};
use sctk::shell::WaylandSurface;
use serde_json::json;
use smithay_client_toolkit as sctk;

use crate::app::App;
use crate::model::MAX_QUERY;

/// The text an IME is still composing: shown at the caret, underlined, and not yet part of the search.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Preedit {
    pub text: String,
    /// The IME's own caret or selection in `text`, as byte offsets; `None` when it hides it.
    pub cursor: Option<(usize, usize)>,
}

impl Preedit {
    /// The part the IME highlights (the clause being converted), drawn inverted; none for a plain caret or a hidden one.
    pub fn marked(&self) -> Option<Range<usize>> {
        self.cursor.filter(|(b, e)| b < e).map(|(b, e)| b..e)
    }
}

#[derive(Default)]
struct Pending {
    preedit: Option<Preedit>,
    commit: Option<String>,
    delete_before: u32,
}

/// What one `done` asks of the search text, in the protocol's order: delete, then insert.
#[derive(Debug, PartialEq, Default)]
pub struct Applied {
    pub delete_before: usize,
    pub commit: String,
    pub preedit_changed: bool,
}

/// The events of one batch wait here until `done`, then apply together. The caret is always the end of the search
/// text (it is typed and deleted at the end only), so `delete_surrounding_text`'s after-length has nothing to cut.
#[derive(Default)]
pub struct TextState {
    pending: Pending,
    pub preedit: Option<Preedit>,
    /// The text input has the keyboard focus (`enter` came, `leave` hasn't).
    pub focused: bool,
}

impl TextState {
    pub fn enter(&mut self) {
        self.focused = true;
        self.pending = Pending::default();
    }

    /// The focus left: nothing composing stays. Whether a preedit was showing.
    pub fn leave(&mut self) -> bool {
        self.focused = false;
        self.pending = Pending::default();
        self.preedit.take().is_some()
    }

    /// An empty or null string is no preedit. A cursor outside the text (or inside a character) is hidden, never a
    /// slice that panics; control characters never show, and a string longer than a search is cut.
    pub fn preedit_string(&mut self, text: Option<String>, begin: i32, end: i32) {
        let text = text.unwrap_or_default();
        let clean: String = text.chars().filter(|c| !c.is_control()).take(MAX_QUERY).collect();
        let untouched = clean == text;
        self.pending.preedit = (!clean.is_empty()).then(|| {
            let at = |v: i32| {
                usize::try_from(v)
                    .ok()
                    .filter(|&v| v <= clean.len() && clean.is_char_boundary(v))
            };
            let cursor = match (untouched, at(begin), at(end)) {
                (true, Some(b), Some(e)) => Some((b.min(e), b.max(e))),
                _ => None,
            };
            Preedit { text: clean, cursor }
        });
    }

    pub fn commit_string(&mut self, text: Option<String>) {
        self.pending.commit = text.filter(|t| !t.is_empty());
    }

    pub fn delete_surrounding_text(&mut self, before: u32, _after: u32) {
        self.pending.delete_before = before;
    }

    /// Apply the batch: the old preedit goes, the surrounding text is deleted, the commit goes in, the new preedit
    /// shows at the caret. A batch with no `preedit_string` has none (it ends one).
    pub fn done(&mut self) -> Applied {
        let p = std::mem::take(&mut self.pending);
        let preedit_changed = p.preedit != self.preedit;
        self.preedit = p.preedit;
        Applied {
            delete_before: p.delete_before as usize,
            commit: p.commit.unwrap_or_default(),
            preedit_changed,
        }
    }
}

/// The bound protocol and the text input of the seat the keyboard comes from.
pub struct Ime {
    manager: ZwpTextInputManagerV3,
    input: Option<(ZwpTextInputV3, WlSeat)>,
    pub state: TextState,
    /// The search text changed since the IME was told, and what changed it.
    pub dirty: Option<ChangeCause>,
    /// The caret rectangle the IME was last told (logical px).
    sent_rect: Option<(i32, i32, i32, i32)>,
}

impl Ime {
    pub fn new(manager: ZwpTextInputManagerV3) -> Ime {
        Ime {
            manager,
            input: None,
            state: TextState::default(),
            dirty: None,
            sent_rect: None,
        }
    }
}

/// The manager's user data (it has no events).
pub struct ImeManager;

impl Dispatch2<ZwpTextInputManagerV3, App> for ImeManager {
    fn event(
        &self,
        _: &mut App,
        _: &ZwpTextInputManagerV3,
        _: <ZwpTextInputManagerV3 as Proxy>::Event,
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
    }
}

/// The text input's user data.
pub struct ImeInput;

impl Dispatch2<ZwpTextInputV3, App> for ImeInput {
    fn event(
        &self,
        app: &mut App,
        _: &ZwpTextInputV3,
        ev: zwp_text_input_v3::Event,
        _: &Connection,
        _: &QueueHandle<App>,
    ) {
        use zwp_text_input_v3::Event as E;
        match ev {
            E::Enter { surface } => app.ime_enter(&surface),
            E::Leave { .. } => app.ime_leave(),
            E::PreeditString {
                text,
                cursor_begin,
                cursor_end,
            } => {
                if let Some(i) = &mut app.ime {
                    i.state.preedit_string(text, cursor_begin, cursor_end);
                }
            }
            E::CommitString { text } => {
                if let Some(i) = &mut app.ime {
                    i.state.commit_string(text);
                }
            }
            E::DeleteSurroundingText {
                before_length,
                after_length,
            } => {
                if let Some(i) = &mut app.ime {
                    i.state.delete_surrounding_text(before_length, after_length);
                }
            }
            E::Done { .. } => app.ime_done(),
            _ => {}
        }
    }
}

impl App {
    /// The keyboard came from `seat`: its text input is the one that follows that seat's focus.
    pub fn ime_attach(&mut self, qh: &QueueHandle<App>, seat: &WlSeat) {
        let Some(ime) = &mut self.ime else { return };
        if ime.input.is_none() {
            ime.input = Some((ime.manager.get_text_input(seat, qh, ImeInput), seat.clone()));
        }
    }

    /// The keyboard went: so does its text input, and with it anything composing.
    pub fn ime_detach(&mut self) {
        let Some(ime) = &mut self.ime else { return };
        if let Some((input, _)) = ime.input.take() {
            input.destroy();
        }
        ime.sent_rect = None;
        ime.dirty = None;
        if ime.state.leave() {
            self.dirty = true;
        }
    }

    /// The switcher has the text focus: turn the IME on for the search box.
    fn ime_enter(&mut self, surface: &WlSurface) {
        if surface != self.layer.wl_surface() {
            return;
        }
        if let Some(ime) = &mut self.ime {
            ime.state.enter();
            ime.dirty = None;
        }
        self.ime_send(true, ChangeCause::Other);
    }

    fn ime_leave(&mut self) {
        let Some(ime) = &mut self.ime else { return };
        if let Some((input, _)) = &ime.input {
            input.disable();
            input.commit();
        }
        ime.sent_rect = None;
        if ime.state.leave() {
            self.trace("preedit", json!({ "text": "" }));
            self.dirty = true;
        }
    }

    /// An IME batch is complete: the search text takes its deletion and commit, the preedit shows at the caret.
    pub fn ime_done(&mut self) {
        let Some(ime) = &mut self.ime else { return };
        let applied = ime.state.done();
        let shown = self.opened_at.is_some() && self.closing_at.is_none();
        if shown && self.edit_search(applied.delete_before, &applied.commit) {
            if let Some(i) = &mut self.ime {
                i.dirty = Some(ChangeCause::InputMethod);
            }
        }
        if applied.preedit_changed {
            let p = self.ime.as_ref().and_then(|i| i.state.preedit.clone());
            self.trace(
                "preedit",
                json!({ "text": p.as_ref().map(|p| p.text.as_str()).unwrap_or(""), "cursor": p.and_then(|p| p.cursor) }),
            );
            self.dirty = true;
        }
    }

    /// Tell the IME what changed since: the search text, and where the caret is drawn (its candidate window goes
    /// there). Once per dispatch, after the frame that placed the caret.
    pub fn ime_flush(&mut self) {
        if self.closing_at.is_some() {
            return;
        }
        let rect = self.ime_rect();
        let Some(ime) = &mut self.ime else { return };
        if ime.input.is_none() || !ime.state.focused {
            return;
        }
        let cause = ime.dirty.take();
        if cause.is_none() && ime.sent_rect == Some(rect) {
            return;
        }
        match cause {
            Some(c) => self.ime_send(false, c),
            None => self.ime_send_rect_only(),
        }
    }

    /// The caret's rectangle in the surface's logical px (the last drawn one; the search box's start before a first).
    fn ime_rect(&self) -> (i32, i32, i32, i32) {
        let s = self.scale.max(1) as f32;
        let [x, y, w, h] = self.caret.unwrap_or_else(|| {
            let b = self.geo().search();
            [b.x, b.y, 1.0, b.h]
        });
        (
            (x / s).round() as i32,
            (y / s).round() as i32,
            (w / s).ceil() as i32,
            (h / s).round() as i32,
        )
    }

    fn ime_send_rect_only(&mut self) {
        let rect = self.ime_rect();
        let Some(ime) = &mut self.ime else { return };
        let Some((input, _)) = &ime.input else { return };
        input.set_cursor_rectangle(rect.0, rect.1, rect.2, rect.3);
        input.commit();
        ime.sent_rect = Some(rect);
    }

    /// Send the search box's state: `full` turns the input on (with its content type), otherwise the text changed
    /// for `cause`.
    fn ime_send(&mut self, full: bool, cause: ChangeCause) {
        let query = self.model.as_ref().map(|m| m.query.clone()).unwrap_or_default();
        let rect = self.ime_rect();
        let Some(ime) = &mut self.ime else { return };
        let Some((input, _)) = &ime.input else { return };
        if full {
            input.enable();
        }
        // the caret is the end; the search text is capped far below the protocol's 4000 bytes
        let end = query.len() as i32;
        input.set_surrounding_text(query, end, end);
        input.set_text_change_cause(cause);
        if full {
            input.set_content_type(ContentHint::empty(), ContentPurpose::Normal);
        }
        input.set_cursor_rectangle(rect.0, rect.1, rect.2, rect.3);
        input.commit();
        ime.sent_rect = Some(rect);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch(s: &mut TextState, preedit: Option<(&str, i32, i32)>, commit: Option<&str>, before: u32) -> Applied {
        if let Some((t, b, e)) = preedit {
            s.preedit_string(Some(t.into()), b, e);
        }
        if let Some(c) = commit {
            s.commit_string(Some(c.into()));
        }
        if before > 0 {
            s.delete_surrounding_text(before, 0);
        }
        s.done()
    }

    #[test]
    fn a_preedit_shows_until_the_commit_replaces_it() {
        let mut s = TextState::default();
        s.enter();
        let a = batch(&mut s, Some(("にほん", 9, 9)), None, 0);
        assert!(a.preedit_changed);
        assert_eq!(a.commit, "");
        assert_eq!(
            s.preedit,
            Some(Preedit {
                text: "にほん".into(),
                cursor: Some((9, 9))
            })
        );
        // the commit batch carries no preedit: it ends the composition and inserts the text
        let a = batch(&mut s, None, Some("日本"), 0);
        assert_eq!((a.commit.as_str(), a.preedit_changed), ("日本", true));
        assert_eq!(s.preedit, None);
    }

    #[test]
    fn nothing_applies_before_done_and_a_batch_applies_once() {
        let mut s = TextState::default();
        s.enter();
        s.preedit_string(Some("a".into()), 0, 0);
        s.commit_string(Some("x".into()));
        assert_eq!(s.preedit, None, "events only wait for done");
        let a = s.done();
        assert_eq!(a.commit, "x");
        let again = s.done();
        assert_eq!(
            again,
            Applied {
                delete_before: 0,
                commit: String::new(),
                preedit_changed: true
            },
            "the next batch is empty: its commit is gone and the preedit with it"
        );
        assert_eq!(s.preedit, None);
    }

    #[test]
    fn an_unchanged_preedit_is_no_change() {
        let mut s = TextState::default();
        batch(&mut s, Some(("か", -1, -1)), None, 0);
        let a = batch(&mut s, Some(("か", -1, -1)), None, 0);
        assert!(!a.preedit_changed);
        assert_eq!(s.preedit.clone().unwrap().cursor, None, "-1 hides the cursor");
    }

    #[test]
    fn a_null_or_empty_preedit_clears_it() {
        let mut s = TextState::default();
        batch(&mut s, Some(("か", 0, 0)), None, 0);
        s.preedit_string(None, 0, 0);
        assert!(s.done().preedit_changed);
        assert_eq!(s.preedit, None);
        batch(&mut s, Some(("か", 0, 0)), None, 0);
        s.preedit_string(Some(String::new()), 0, 0);
        assert!(s.done().preedit_changed);
        assert_eq!(s.preedit, None);
    }

    #[test]
    fn delete_surrounding_text_comes_with_the_commit_of_one_batch() {
        let mut s = TextState::default();
        let a = batch(&mut s, None, Some("日本"), 6);
        assert_eq!((a.delete_before, a.commit.as_str()), (6, "日本"));
        assert_eq!(s.done().delete_before, 0, "once");
    }

    #[test]
    fn a_cursor_off_the_text_or_inside_a_character_is_hidden() {
        let mut s = TextState::default();
        for (b, e) in [(1, 1), (0, 99), (-2, 0), (3, 1)] {
            s.preedit_string(Some("日本".into()), b, e);
            s.done();
            let cursor = s.preedit.as_ref().unwrap().cursor;
            assert_eq!(cursor, None, "({b}, {e}) is not on 日本's character boundaries");
        }
        s.preedit_string(Some("日本".into()), 6, 3);
        s.done();
        assert_eq!(
            s.preedit.clone().unwrap().cursor,
            Some((3, 6)),
            "a selection in either order"
        );
    }

    #[test]
    fn only_a_range_with_something_in_it_is_highlighted() {
        let mut s = TextState::default();
        let mut marked = |b: i32, e: i32| {
            s.preedit_string(Some("にほんご".into()), b, e);
            s.done();
            s.preedit.as_ref().unwrap().marked()
        };
        assert_eq!(marked(3, 9), Some(3..9));
        assert_eq!(marked(9, 3), Some(3..9), "in either order");
        assert_eq!(marked(0, 12), Some(0..12), "all of it");
        assert_eq!(marked(6, 6), None, "a caret");
        assert_eq!(marked(-1, -1), None, "hidden");
        for (b, e) in [(1, 9), (3, 8), (3, 99), (-1, 6), (i32::MIN, i32::MAX)] {
            assert_eq!(marked(b, e), None, "({b}, {e}) is not on the text's character boundaries");
        }
    }

    #[test]
    fn control_characters_never_show_and_a_preedit_is_cut_at_the_search_limit() {
        let mut s = TextState::default();
        s.preedit_string(Some("a\u{7}b".into()), 1, 1);
        s.done();
        let p = s.preedit.clone().unwrap();
        assert_eq!((p.text.as_str(), p.cursor), ("ab", None), "its offsets no longer fit");
        s.preedit_string(Some("あ".repeat(MAX_QUERY + 50)), 0, 0);
        s.done();
        assert_eq!(s.preedit.clone().unwrap().text.chars().count(), MAX_QUERY);
        s.preedit_string(Some("\u{7}".into()), 0, 0);
        s.done();
        assert_eq!(s.preedit, None, "only controls: nothing to show");
    }

    #[test]
    fn leaving_the_focus_drops_the_composition_and_what_was_pending() {
        let mut s = TextState::default();
        s.enter();
        batch(&mut s, Some(("か", 0, 0)), None, 0);
        s.commit_string(Some("x".into()));
        assert!(s.leave(), "a preedit was showing");
        assert!(!s.focused);
        assert_eq!(s.done().commit, "", "the half batch is gone");
        assert!(!s.leave(), "nothing left to drop");
    }
}
