//! What the switcher shows and does, through Liascape's own CLI (`liascape-backend`, the launcher's
//! `$LIASCAPE_BACKEND`): `switcher-list` at every open (the list, the library to search, the look:
//! `src/backend/Web/SwitcherOps.cs`), `switcher-pick <path>` on Enter (handed to a running backend, else run
//! there). Both work with the app closed; nothing here reads a state file itself.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Deserialize;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub clip: Option<String>,
    pub anim: Option<String>,
    pub still: Option<String>,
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
    let mut child = Command::new(cli()?)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("can't run liascape-backend: {e}"))?;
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

pub fn fetch() -> Result<Listing, String> {
    let (ok, out, err) = run(&["switcher-list"], Duration::from_secs(10))?;
    if !ok {
        return Err(format!("liascape-backend switcher-list failed: {}", err.trim()));
    }
    parse(&out)
}

pub fn parse(json: &str) -> Result<Listing, String> {
    let l: Listing = serde_json::from_str(json).map_err(|e| format!("switcher-list answered something else: {e}"))?;
    if let Some(bad) = l.list.iter().chain(l.current.iter()).find(|&&i| i >= l.items.len()) {
        return Err(format!("switcher-list names item {bad} of {}", l.items.len()));
    }
    Ok(l)
}

/// Enter: plays `path` (or why not, in the CLI's own words).
pub fn pick(path: &str) -> Result<(), String> {
    let (ok, _, err) = run(&["switcher-pick", path], Duration::from_secs(30))?;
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
        assert!(!l.look.motion && l.look.glows && l.look.translucent);
    }

    #[test]
    fn a_listing_naming_a_missing_item_is_refused() {
        let bad = SAMPLE.replace(r#""list":[1,0]"#, r#""list":[1,2]"#);
        assert!(parse(&bad).unwrap_err().contains("item 2 of 2"));
    }
}
