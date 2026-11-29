//! The logo as SNI pixmaps (ARGB32, network byte order), in both variants and at the sizes bars draw tray icons
//! (`icons/<variant>-<N>.png`, written by app/icon/generate.py): the bar picks the nearest and scales it.

#[derive(Clone)]
pub struct Icons {
    pub night: Vec<ksni::Icon>,
    pub lavender: Vec<ksni::Icon>,
}

const NIGHT: [&[u8]; 4] = [
    include_bytes!("../icons/night-22.png"),
    include_bytes!("../icons/night-32.png"),
    include_bytes!("../icons/night-48.png"),
    include_bytes!("../icons/night-64.png"),
];
const LAVENDER: [&[u8]; 4] = [
    include_bytes!("../icons/lavender-22.png"),
    include_bytes!("../icons/lavender-32.png"),
    include_bytes!("../icons/lavender-48.png"),
    include_bytes!("../icons/lavender-64.png"),
];

impl Icons {
    pub fn load() -> Icons {
        Icons { night: NIGHT.iter().filter_map(|b| decode(b)).collect(), lavender: LAVENDER.iter().filter_map(|b| decode(b)).collect() }
    }
}

fn decode(bytes: &[u8]) -> Option<ksni::Icon> {
    let mut r = png::Decoder::new(std::io::Cursor::new(bytes)).read_info().ok()?;
    let mut buf = vec![0; r.output_buffer_size()?];
    let info = r.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let mut data = buf[..info.buffer_size()].to_vec();
    for px in data.chunks_exact_mut(4) {
        px.rotate_right(1); // RGBA → ARGB
    }
    Some(ksni::Icon { width: info.width as i32, height: info.height as i32, data })
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_pixmap_decodes_at_its_size() {
        let i = super::Icons::load();
        for set in [&i.night, &i.lavender] {
            let sizes: Vec<i32> = set.iter().map(|p| p.width).collect();
            assert_eq!(sizes, [22, 32, 48, 64]);
            assert!(set.iter().all(|p| p.height == p.width && p.data.len() == (p.width * p.width * 4) as usize));
        }
    }
}
