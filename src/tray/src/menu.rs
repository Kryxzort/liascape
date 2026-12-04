//! The tray item and its menu (ksni: StatusNotifierItem + com.canonical.dbusmenu). The menu is built from the backend's
//! `GET /tray` answer (`State`); a click only queues a `Cmd` for the worker thread (`backend::worker`), never blocks the
//! D-Bus thread. Labels follow the app's own words (the playlist bar's "Play", the top bar's "Nothing is playing").

use std::sync::mpsc::Sender;

use ksni::menu::{CheckmarkItem, MenuItem, RadioGroup, RadioItem, StandardItem, SubMenu};
use serde::Deserialize;

use crate::icon::Icons;

/// What the menu shows: `GET /tray` (src/backend/Web/AppOps.cs `TrayState`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct State {
    pub show_tray_icon: bool,
    pub playing: Option<Item>,
    pub paused: bool,
    pub muted: bool,
    pub volume: i32,
    pub playlist: Playlist,
    pub playlists: Vec<String>,
    pub recent: Vec<Item>,
}

impl Default for State {
    fn default() -> Self {
        State {
            show_tray_icon: true,
            playing: None,
            paused: false,
            muted: false,
            volume: 100,
            playlist: Playlist::default(),
            playlists: Vec::new(),
            recent: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Item {
    pub path: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Playlist {
    pub active: bool,
    pub name: Option<String>,
}

/// What a click asks the worker to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// a keybind action (`POST /action {name}`, else `liascape <name>`)
    Action(&'static str),
    /// a volume change in points (`POST /volume {delta}`, the volume keys' own route: the playing item's volume or the
    /// global, as Settings says; else `liascape volume up|down`, once per 5)
    VolumeBy(i32),
    /// one wallpaper (`POST /apply {path}`, else `liascape apply <path>`)
    Apply(String),
    /// a saved playlist (`POST /playlist/play-named {name}`, else `liascape play-playlist <name>`)
    PlayNamed(String),
    /// the app's window (the launcher), with the bar's activation token when it gave one
    Open(Option<String>),
    /// with no backend: read what plays through the CLI (`liascape tray-state`)
    Refresh,
    Quit,
}

pub struct Tray {
    pub state: State,
    pub light: bool,
    pub can_open: bool,
    pub icons: Icons,
    pub tx: Sender<Cmd>,
    pub scroll: Scroll,
}

/// Turns the bars' `Scroll` deltas into whole volume steps. Qt bars send 120 a notch and a touchpad's smaller parts of one;
/// GTK bars send a notch as a small number.
#[derive(Debug, Default)]
pub struct Scroll {
    rest: i32,
}

impl Scroll {
    const NOTCH: i32 = 120;
    const SMALL: i32 = 5;

    /// whole steps up (+) or down (−)
    fn steps(&mut self, delta: i32) -> i32 {
        if delta.abs() <= Self::SMALL {
            return delta.signum();
        }
        if self.rest.signum() * delta.signum() < 0 {
            self.rest = 0;
        }
        // a bar may send any i32; more than a few notches at once is no wheel
        self.rest += delta.clamp(-5 * Self::NOTCH, 5 * Self::NOTCH);
        let steps = self.rest / Self::NOTCH;
        self.rest %= Self::NOTCH;
        steps
    }
}

impl Tray {
    fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
}

// a title as a menu label: dbusmenu reads `_` as a mnemonic's mark and `__` as an underscore
fn plain(text: &str) -> String {
    text.replace('_', "__")
}

fn action(label: &str, name: &'static str) -> MenuItem<Tray> {
    StandardItem { label: label.into(), activate: Box::new(move |t: &mut Tray| t.send(Cmd::Action(name))), ..Default::default() }
        .into()
}

fn label(text: String) -> MenuItem<Tray> {
    StandardItem { label: text, enabled: false, ..Default::default() }.into()
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "liascape".into()
    }

    fn title(&self) -> String {
        "Liascape".into()
    }

    // Left-click opens the app (every bar calls Activate on a left-click of an item that isn't ItemIsMenu)
    fn activate(&mut self, _x: i32, _y: i32) {
        if self.can_open {
            self.send(Cmd::Open(ksni::current_xdg_activation_token()));
        }
    }

    // over the icon: the volume, which the menu can't step through (the bar closes it after each click)
    fn scroll(&mut self, delta: i32, orientation: ksni::Orientation) {
        if orientation != ksni::Orientation::Vertical {
            return;
        }
        let steps = self.scroll.steps(delta);
        for _ in 0..steps.abs() {
            self.send(Cmd::Action(if steps > 0 { "volume-up" } else { "volume-down" }));
        }
    }

    // No icon name, only pixmaps: Quickshell's tray (DMS, noctalia 4) and noctalia 5 draw a named icon from the theme and
    // never fall back to the pixmap when the name isn't there; waybar falls back. Pixmaps work in all of them.
    fn icon_name(&self) -> String {
        String::new()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        if self.light { self.icons.lavender.clone() } else { self.icons.night.clone() }
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Liascape".into(),
            description: self.state.playing.as_ref().map(|p| p.title.clone()).unwrap_or_default(),
            ..Default::default()
        }
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    // a bar is about to show the menu (not every bar says so): with no backend its state is read again, the menu following
    // when it is there (this thread never waits)
    fn menu_about_to_show(&mut self) {
        self.send(Cmd::Refresh);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let s = &self.state;
        let mut m = Vec::new();
        m.push(label(s.playing.as_ref().map(|p| plain(&p.title)).unwrap_or_else(|| "Nothing is playing".into())));
        m.push(MenuItem::Separator);
        m.push(match (&s.playing, s.paused) {
            (None, _) => action("Play", "play"),
            (Some(_), true) => action("Resume", "toggle-pause"),
            (Some(_), false) => action("Pause", "toggle-pause"),
        });
        m.push(action("Next", "next"));
        m.push(action("Previous", "previous"));
        m.push(MenuItem::Separator);
        m.push(
            CheckmarkItem {
                label: "Mute".into(),
                checked: s.muted,
                activate: Box::new(|t: &mut Tray| t.send(Cmd::Action("toggle-mute"))),
                ..Default::default()
            }
            .into(),
        );
        m.push(
            SubMenu {
                label: "Volume".into(),
                submenu: volume_levels(s.volume),
                ..Default::default()
            }
            .into(),
        );
        m.push(MenuItem::Separator);
        m.push(
            CheckmarkItem {
                label: "Play the playlist".into(),
                checked: s.playlist.active,
                activate: Box::new(|t: &mut Tray| {
                    let name = if t.state.playlist.active { "stop-playlist" } else { "play-playlist" };
                    t.send(Cmd::Action(name))
                }),
                ..Default::default()
            }
            .into(),
        );
        // the playing playlist ticked (the bar's name while a rotation runs); a pick plays that one
        let names = s.playlists.clone();
        let selected = match (&s.playlist.name, s.playlist.active) {
            (Some(n), true) => names.iter().position(|x| x == n).unwrap_or(usize::MAX),
            _ => usize::MAX,
        };
        m.push(
            SubMenu {
                label: "Playlists".into(),
                enabled: !names.is_empty(),
                submenu: if names.is_empty() {
                    Vec::new()
                } else {
                    vec![
                        RadioGroup {
                            selected,
                            select: Box::new(move |t: &mut Tray, i| {
                                if let Some(n) = names.get(i) {
                                    t.send(Cmd::PlayNamed(n.clone()))
                                }
                            }),
                            options: s.playlists.iter().map(|n| RadioItem { label: plain(n), ..Default::default() }).collect(),
                        }
                        .into(),
                    ]
                },
                ..Default::default()
            }
            .into(),
        );
        m.push(
            SubMenu {
                label: "Recent".into(),
                enabled: !s.recent.is_empty(),
                submenu: s
                    .recent
                    .iter()
                    .map(|r| {
                        let path = r.path.clone();
                        StandardItem {
                            label: plain(&r.title),
                            activate: Box::new(move |t: &mut Tray| t.send(Cmd::Apply(path.clone()))),
                            ..Default::default()
                        }
                        .into()
                    })
                    .collect(),
                ..Default::default()
            }
            .into(),
        );
        m.push(MenuItem::Separator);
        m.push(
            StandardItem {
                label: "Open Liascape".into(),
                enabled: self.can_open,
                activate: Box::new(|t: &mut Tray| t.send(Cmd::Open(None))),
                ..Default::default()
            }
            .into(),
        );
        m.push(StandardItem { label: "Quit".into(), activate: Box::new(|t: &mut Tray| t.send(Cmd::Quit)), ..Default::default() }.into());
        m
    }
}

/// The levels the Volume submenu offers: one pick sets one, because a bar closes the menu after every click.
pub const VOLUME_LEVELS: [i32; 5] = [0, 25, 50, 75, 100];

// The levels as a radio group, the current one ticked; a volume between them (a slider's 42) shows as a label above.
fn volume_levels(current: i32) -> Vec<MenuItem<Tray>> {
    let selected = VOLUME_LEVELS.iter().position(|&l| l == current);
    let mut v = Vec::new();
    if selected.is_none() {
        v.push(label(format!("{current} %")));
    }
    v.push(
        RadioGroup {
            selected: selected.unwrap_or(usize::MAX),
            select: Box::new(|t: &mut Tray, i| {
                if let Some(l) = VOLUME_LEVELS.get(i) {
                    // from what the menu shows now, so a pick lands on the level
                    let delta = l - t.state.volume;
                    t.send(Cmd::VolumeBy(delta))
                }
            }),
            options: VOLUME_LEVELS.iter().map(|l| RadioItem { label: format!("{l} %"), ..Default::default() }).collect(),
        }
        .into(),
    );
    v
}
