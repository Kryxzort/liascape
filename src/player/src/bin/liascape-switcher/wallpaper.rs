//! The playing wallpaper's own picture, for Settings → "Quick switcher background" → Wallpaper: the player's `capture`
//! of the output the switcher opened on (the composed frame, nothing of the windows over it), asked on a thread of its
//! own over the player's socket, decoded there and handed to the loop (`Msg::Wallpaper`). The desktop's copy can't
//! stand in: a screencopy holds the windows too. Guard: scripts/test-switcher.sh § drive "…the playing wallpaper"

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

use calloop::channel::Sender;
use serde_json::{Value, json};

use crate::app::Msg;

/// The longest the player is waited for (a capture is one readback and a PNG write: tens of ms).
const WAIT: Duration = Duration::from_secs(3);

/// The picture, RGBA8 rows top-down: its size and pixels.
pub struct Picture {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

/// Ask for `output`'s picture (the compositor's name for it) off the loop; the answer comes as `Msg::Wallpaper`.
pub fn fetch(output: Option<String>, tx: Sender<Msg>) {
    std::thread::spawn(move || {
        let _ = tx.send(Msg::Wallpaper(capture(output.as_deref())));
    });
}

fn capture(output: Option<&str>) -> Result<Picture, String> {
    let sock = liascape_player::paths::socket();
    let dir = sock.parent().ok_or("no folder for the player's socket")?;
    let file = dir.join(format!("liascape-switcher-wallpaper-{}.png", std::process::id()));
    let path = file.to_string_lossy().into_owned();
    let stream = UnixStream::connect(&sock).map_err(|e| format!("no wallpaper playing ({e})"))?;
    stream.set_read_timeout(Some(WAIT)).map_err(|e| e.to_string())?;
    let mut rd = BufReader::new(&stream);
    let mut id = 0;
    let mut ask = |cmd: &str, args: Value| -> Result<Value, Value> {
        id += 1;
        writeln!(&stream, "{}", json!({ "id": id, "cmd": cmd, "args": args })).map_err(|e| json!(e.to_string()))?;
        let mut line = String::new();
        loop {
            line.clear();
            if rd.read_line(&mut line).map_err(|e| json!(e.to_string()))? == 0 {
                return Err(json!("the player closed the connection"));
            }
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if v["id"] != json!(id) {
                continue;
            }
            return if v["ok"] == json!(true) {
                Ok(v["result"].clone())
            } else {
                Err(v["error"].clone())
            };
        }
    };
    // the switcher's own output; else the player's first (every screen plays the same wallpaper until per-screen
    // wallpapers exist), so a name the player knows by another (a nested or headless compositor) still shows one
    let mine = output.map(|o| ask("capture", json!({ "target": format!("out:{o}"), "path": path })));
    let done = match mine {
        Some(Ok(r)) => Ok(r),
        _ => {
            let state = ask("state", json!({})).map_err(|e| e.to_string())?;
            let first = state["outputs"][0]["name"]
                .as_str()
                .ok_or("the player shows no output")?
                .to_string();
            ask("capture", json!({ "target": format!("out:{first}"), "path": path }))
        }
    };
    done.map_err(|e| format!("the player's capture failed: {e}"))?;
    let bytes = std::fs::read(&file).map_err(|e| e.to_string());
    let _ = std::fs::remove_file(&file);
    decode(&bytes?)
}

/// A PNG's pixels as opaque RGBA8.
fn decode(bytes: &[u8]) -> Result<Picture, String> {
    let mut d = png::Decoder::new(std::io::Cursor::new(bytes));
    d.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut r = d.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; r.output_buffer_size().ok_or("a picture too big to decode")?];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width as usize, info.height as usize);
    let ch = match info.color_type {
        png::ColorType::Rgba => 4,
        png::ColorType::GrayscaleAlpha => 2,
        c => return Err(format!("a {c:?} picture")),
    };
    let mut px = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = &buf[y * info.line_size..];
        for x in 0..w {
            let p = &row[x * ch..x * ch + ch];
            let (r, g, b) = if ch == 4 {
                (p[0], p[1], p[2])
            } else {
                (p[0], p[0], p[0])
            };
            px.extend_from_slice(&[r, g, b, 255]);
        }
    }
    Ok(Picture {
        w: w as u32,
        h: h as u32,
        px,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_captured_frame_decodes_opaque() {
        let mut bytes = Vec::new();
        {
            let mut e = png::Encoder::new(&mut bytes, 2, 1);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[255, 0, 0, 0, 0, 255]).unwrap();
            w.finish().unwrap();
        }
        let p = decode(&bytes).unwrap();
        assert_eq!((p.w, p.h), (2, 1));
        assert_eq!(p.px, vec![255, 0, 0, 255, 0, 0, 255, 255]);
    }
}
