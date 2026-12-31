//! What the switcher shows and does, through Liascape's own CLI (`liascape-backend`, the launcher's
//! `$LIASCAPE_BACKEND`): `switcher-list` at every open (the list for the screen it opened on, the library to
//! search, the look: `src/backend/Web/SwitcherOps.cs`), `switcher-pick <path>` on Enter (handed to a running backend, else run
//! there). Both work with the app closed; nothing here reads a state file itself.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub clip: Option<String>,
    pub anim: Option<String>,
    pub still: Option<String>,
    /// The grid card's picture: a JPEG or a PNG (the still, or a first frame the Library's cache holds).
    #[serde(default)]
    pub card: Option<String>,
    /// What `first_frame` makes a picture of: without a `card`, the GIF, WebP or video; with one, the item's video, for a
    /// card the still is too small for.
    #[serde(default)]
    pub frame_of: Option<String>,
    /// `frame_of`'s frame the Library's cache already holds (at `stills::FRAME_W`), when it is a video.
    #[serde(default)]
    pub frame: Option<String>,
}

impl Preview {
    /// The files to try in order: the animated ones first (the clip, then the gif), the still last.
    pub fn order(&self) -> Vec<String> {
        [&self.clip, &self.anim, &self.still]
            .into_iter()
            .flatten()
            .cloned()
            .collect()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub path: String,
    pub title: String,
    #[serde(default)]
    pub scene: bool,
    pub workshop_id: Option<String>,
    #[serde(default)]
    pub preview: Preview,
}

/// The colours of the app's theme the switcher draws with (`src/backend/Models/AppTheme.cs`, the UI's CSS
/// variables): `#rrggbb` strings.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Theme {
    pub bg_crust: String,
    pub surface0: String,
    pub surface1: String,
    pub surface2: String,
    pub text_color: String,
    pub subtext: String,
    pub muted: String,
    pub accent: String,
    pub danger: String,
}

/// The app's look toggles: "Glow effects", "Smooth window animations", "Live wallpaper behind all tabs" (translucent
/// chrome, the UI's `.bg-live`).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Look {
    pub theme: Theme,
    pub glows: bool,
    pub motion: bool,
    pub translucent: bool,
    /// Settings → "Quick switcher background".
    #[serde(default)]
    pub background: Background,
}

impl Default for Look {
    /// The app's own defaults (`ThemeService.Default`, Catppuccin Mocha): what a failed listing says its reason in.
    fn default() -> Look {
        let c = |s: &str| s.to_string();
        Look {
            theme: Theme {
                bg_crust: c("#11111b"),
                surface0: c("#313244"),
                surface1: c("#45475a"),
                surface2: c("#585b70"),
                text_color: c("#cdd6f4"),
                subtext: c("#a6adc8"),
                muted: c("#6c7086"),
                accent: c("#89b4fa"),
                danger: c("#f38ba8"),
            },
            glows: true,
            motion: true,
            translucent: false,
            background: Background::default(),
        }
    }
}

/// What shows behind the switcher (`AppSettings.SwitcherBackground`, `SwitcherBlurPx`, `SwitcherDim`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Background {
    /// `blur` (the desktop blurred under the theme's dim), `dim` (the desktop sharp under `dim`) or `wallpaper` (the
    /// playing wallpaper's own picture).
    pub mode: String,
    /// The blur's strength: its gaussian's sigma in CSS px.
    pub blur_px: f32,
    /// The dim's amount in `dim` mode, 0-100.
    pub dim: f32,
}

impl Default for Background {
    fn default() -> Background {
        Background {
            mode: "blur".into(),
            blur_px: 30.0,
            dim: 60.0,
        }
    }
}

/// One of what Ctrl+Tab steps through: the bar (or the library) first, then each saved playlist.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Playlist {
    /// What it was saved as (none: an unsaved bar, or the library).
    pub name: Option<String>,
    /// `sequential` | `shuffle` | `library`
    pub mode: String,
    /// Its cards in its order (the bar's: played ones to the left of what plays), indexes into `items`.
    pub list: Vec<usize>,
    /// Where it opens in `list`.
    pub start: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    /// `sequential` | `shuffle` (the playlist bar's items) | `library`
    pub mode: String,
    /// What plays now, as an index into `items`.
    pub current: Option<usize>,
    /// Where the selection starts in `list`.
    pub start: usize,
    /// The carousel's items, indexes into `items`.
    pub list: Vec<usize>,
    /// The library by recent (what typing searches), then any playlist item it doesn't hold.
    pub items: Vec<Item>,
    #[serde(default)]
    pub library: Option<usize>,
    /// The backend couldn't read which wallpapers the user hid: it lists none of the library (`Model::empty_words`).
    #[serde(default)]
    pub hidden_unread: bool,
    /// What Ctrl+Tab steps through, the list above first (`SwitcherOps.List`).
    #[serde(default)]
    pub playlists: Vec<Playlist>,
    pub look: Look,
}

/// The CLI: `$LIASCAPE_BACKEND`, which the launcher always sets.
fn cli() -> Result<String, String> {
    std::env::var("LIASCAPE_BACKEND")
        .ok()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "LIASCAPE_BACKEND isn't set: start it as `liascape switcher`".to_string())
}

/// Run the CLI with `args`, at most `limit`: (exit success, stdout, stderr).
fn run(args: &[&str], limit: Duration) -> Result<(bool, String, String), String> {
    run_told(args, limit, None)
}

/// `run`, its stdin the line `told` brings (JSON), whenever it does.
fn run_told(args: &[&str], limit: Duration, told: Option<Opened>) -> Result<(bool, String, String), String> {
    let mut child = Command::new(cli()?)
        .args(args)
        .stdin(if told.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("can't run liascape-backend: {e}"))?;
    if let (Some(told), Some(mut stdin)) = (told, child.stdin.take()) {
        std::thread::spawn(move || {
            let line = told.recv().ok().and_then(|s| serde_json::to_string(&s).ok());
            // a CLI that didn't need it is gone by now: nothing to tell
            let _ = writeln!(stdin, "{}", line.unwrap_or_default());
        });
    }
    let mut out = child.stdout.take().expect("piped");
    let mut err = child.stderr.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let until = Instant::now() + limit;
    let status = loop {
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            break st;
        }
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!(
                "liascape-backend {} didn't answer within {} s",
                args[0],
                limit.as_secs()
            ));
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    Ok((
        status.success(),
        reader.join().unwrap_or_default(),
        err_reader.join().unwrap_or_default(),
    ))
}

/// What `surface_enter` (`wl.rs`) sends once: the screen the switcher opened on, `None` when the compositor didn't name it.
pub type Opened = Receiver<Option<Screen>>;

/// The list. `opened`: the screen it opened on, which decides whose list it is when the keybinds act on the focused
/// screen, as for Enter. The CLI is started before the window is on a screen and reads it from stdin only when it
/// decides: starting it afterwards would open the switcher later by the CLI's whole start. `None`: any list does (the look).
pub fn fetch(opened: Option<Opened>) -> Result<Listing, String> {
    let args: &[&str] = if opened.is_some() { &["switcher-list", "--opened-on", "-"] } else { &["switcher-list"] };
    let (ok, out, err) = run_told(args, Duration::from_secs(10), opened)?;
    if !ok {
        // on one line: the switcher shows it
        let why = err.split_whitespace().collect::<Vec<_>>().join(" ");
        return Err(format!("liascape-backend switcher-list failed: {why}"));
    }
    parse(&out)
}

pub fn parse(json: &str) -> Result<Listing, String> {
    let l: Listing = serde_json::from_str(json).map_err(|e| format!("switcher-list answered something else: {e}"))?;
    let named = l.playlists.iter().flat_map(|p| p.list.iter());
    if let Some(bad) = l.list.iter().chain(l.current.iter()).chain(named).find(|&&i| i >= l.items.len()) {
        return Err(format!("switcher-list names item {bad} of {}", l.items.len()));
    }
    Ok(l)
}

/// A first frame of `file` (a GIF, a WebP, a video) for a grid card, `width` px wide at most, made by the CLI in the
/// Library's own cache: the JPEG's path. Blocks for an ffmpeg run: only a stills worker calls it (`stills.rs`), never the loop.
pub fn first_frame(file: &str, width: u32) -> Result<String, String> {
    let w = width.to_string();
    let (ok, out, err) = run(&["switcher-still", file, &w], Duration::from_secs(30))?;
    let jpg = out.trim();
    if !ok || jpg.is_empty() {
        return Err(format!("liascape-backend switcher-still failed: {}", err.trim()));
    }
    Ok(jpg.to_string())
}

/// The screen the switcher opened on, in the compositor's words (`wl_output`): the backend finds its own setup of it by
/// them (two monitors of one model by the serial in the description), never by the connector alone.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Screen {
    pub connector: String,
    pub make: String,
    pub model: String,
    pub description: String,
}

/// `switcher-pick`'s arguments: the path, the saved playlist it was picked in, then the screen the switcher opened on.
fn pick_args(path: &str, playlist: Option<&str>, screen: Option<&Screen>) -> Vec<String> {
    let mut args = vec!["switcher-pick".to_string(), path.to_string()];
    args.extend(playlist.map(str::to_string));
    if let Some(json) = screen.and_then(|s| serde_json::to_string(s).ok()) {
        args.extend(["--opened-on".to_string(), json]);
    }
    args
}

/// Enter: plays `path`, from the saved `playlist` it was picked in when one is named (or why not, in the CLI's own
/// words). Whether on `screen` alone or on every one is the backend's to say (`SwitcherOps.Pick`).
pub fn pick(path: &str, playlist: Option<&str>, screen: Option<&Screen>) -> Result<(), String> {
    let args = pick_args(path, playlist, screen);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (ok, _, err) = run(&args, Duration::from_secs(30))?;
    if ok {
        return Ok(());
    }
    // "liascape switcher-pick: <why>" → "<why>"
    let why = err
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("it didn't play")
        .trim();
    Err(why.split_once(": ").map(|(_, w)| w).unwrap_or(why).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = include_str!("testdata/listing.json");

    #[test]
    fn a_listing_parses_and_previews_go_animated_first() {
        let l = parse(SAMPLE).unwrap();
        assert_eq!(l.list, vec![1, 0]);
        assert_eq!(l.items[0].preview.order(), vec!["/c.mp4", "/a.jpg"]);
        assert_eq!(l.items[1].preview.order(), vec!["/s.gif"]);
        assert_eq!(l.items[0].preview.card.as_deref(), Some("/a.jpg"));
        assert_eq!(l.items[1].preview.frame_of.as_deref(), Some("/s.gif"), "no JPEG or PNG: its first frame asked for");
        assert!(!l.look.motion && l.look.glows && l.look.translucent);
    }

    #[test]
    fn enter_names_the_screen_after_the_playlist() {
        let s = Screen {
            connector: "DP-2".into(),
            make: "Acme".into(),
            model: "X1".into(),
            description: "Acme X1 SN42 (DP-2)".into(),
        };
        let json = r#"{"connector":"DP-2","make":"Acme","model":"X1","description":"Acme X1 SN42 (DP-2)"}"#;
        assert_eq!(pick_args("/a", None, None), ["switcher-pick", "/a"]);
        assert_eq!(pick_args("/a", None, Some(&s)), ["switcher-pick", "/a", "--opened-on", json]);
        assert_eq!(
            pick_args("/a", Some("Night"), Some(&s)),
            ["switcher-pick", "/a", "Night", "--opened-on", json]
        );
    }

    #[test]
    fn a_listing_naming_a_missing_item_is_refused() {
        let bad = SAMPLE.replace(r#""list":[1,0]"#, r#""list":[1,2]"#);
        assert!(parse(&bad).unwrap_err().contains("item 2 of 2"));
        let bad = SAMPLE.replace(r#""list":[0],"start":0"#, r#""list":[3],"start":0"#);
        assert!(parse(&bad).unwrap_err().contains("item 3 of 2"), "a saved playlist's too");
    }

    #[test]
    fn the_playlists_parse_the_bar_first() {
        let l = parse(SAMPLE).unwrap();
        let names: Vec<_> = l.playlists.iter().map(|p| p.name.as_deref()).collect();
        assert_eq!(names, vec![None, Some("Night")]);
        assert_eq!(l.playlists[1].list, vec![0]);
    }
}
