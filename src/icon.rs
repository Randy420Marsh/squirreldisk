//! The app icon: a squirrel holding a hard drive, in a teal tile with a mint rim.
//! The master is the drawing `assets/icon/icon.svg` and its 1024 px PNG
//! (`icon-1024.png`); every other icon file, down to 16 px, is scaled from
//! that one PNG by [`write_assets`]. The binary carries the 512 px copy for
//! the window icon, the home screen and the animated macOS Dock tile, where
//! a scan's progress runs round the rim.
#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use tiny_skia::{Color, FilterQuality, LineCap, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

/// The 512 px icon, written by [`write_assets`] from the master.
const ART: &[u8] = include_bytes!("../assets/icon/icon-512.png");

/// What the rim shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ring {
    /// Default look: the plain rim.
    Full,
    /// Scan progress, 0.0 – 1.0, filling the rim clockwise from the top.
    Progress(f32),
    /// Progress unknown (folder scans): a lit arc running round the rim.
    Spinner(f32),
}

#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub ring: Ring,
    /// Sway of the icon in degrees, about its centre.
    pub wobble: f32,
    /// Vertical hop in canvas units of 100 (negative = up).
    pub hop: f32,
}

impl Frame {
    pub const IDLE: Frame = Frame { ring: Ring::Full, wobble: 0.0, hop: 0.0 };
}

/// The rim, as in `icon.svg`: how far its middle is from the edge, its
/// corner radius there and its width, in canvas units of 100.
const RIM: (f32, f32, f32) = (2.93, 19.73, 3.2);
const LIT: [u8; 3] = [0xff, 0xc9, 0x4d];

fn art() -> &'static Pixmap {
    static ART_PM: std::sync::OnceLock<Pixmap> = std::sync::OnceLock::new();
    ART_PM.get_or_init(|| Pixmap::decode_png(ART).expect("embedded icon"))
}

/// `src` scaled to `size`: halved with a 2×2 box filter while it is at least
/// twice too big (a mipmap, so fine detail averages instead of aliasing),
/// then drawn bicubic for the rest.
fn scaled(src: &Pixmap, size: u32) -> Pixmap {
    let mut cur = src.clone();
    while cur.width() >= size * 2 {
        let (w, h) = (cur.width() / 2, cur.height() / 2);
        let mut half = Pixmap::new(w, h).expect("icon size");
        let s = cur.pixels();
        let sw = cur.width() as usize;
        for (i, out) in half.pixels_mut().iter_mut().enumerate() {
            let (x, y) = (i % w as usize * 2, i / w as usize * 2);
            let q = [s[y * sw + x], s[y * sw + x + 1], s[(y + 1) * sw + x], s[(y + 1) * sw + x + 1]];
            let avg = |f: fn(&tiny_skia::PremultipliedColorU8) -> u8| ((q.iter().map(|p| f(p) as u32).sum::<u32>() + 2) / 4) as u8;
            *out = tiny_skia::PremultipliedColorU8::from_rgba(avg(|p| p.red()), avg(|p| p.green()), avg(|p| p.blue()), avg(|p| p.alpha())).expect("premultiplied average");
        }
        cur = half;
    }
    if cur.width() == size {
        return cur;
    }
    let mut out = Pixmap::new(size, size).expect("icon size");
    let k = size as f32 / cur.width() as f32;
    out.draw_pixmap(0, 0, cur.as_ref(), &PixmapPaint { quality: FilterQuality::Bicubic, ..PixmapPaint::default() }, Transform::from_scale(k, k), None);
    out
}

/// The rim's middle line as points, clockwise from the middle of the top
/// edge, each with how far along the line it is (0 to 1).
fn rim_points() -> Vec<(f32, f32, f32)> {
    let (edge, r, _) = RIM;
    let (lo, hi) = (edge + r, 100.0 - edge - r);
    let mut pts = vec![(50.0, edge)];
    // top right, bottom right, bottom left, top left; from `a` a quarter turn on
    for (cx, cy, a) in [(hi, lo, 0.0), (hi, hi, 0.25), (lo, hi, 0.5), (lo, lo, 0.75)] {
        for i in 0..=16 {
            let t = (a + i as f32 / 64.0) * std::f32::consts::TAU;
            pts.push((cx + r * t.sin(), cy - r * t.cos()));
        }
    }
    pts.push((50.0, edge));
    let mut along = 0.0;
    let mut out = vec![(50.0, edge, 0.0)];
    for w in pts.windows(2) {
        along += (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1);
        out.push((w[1].0, w[1].1, along));
    }
    out.iter_mut().for_each(|p| p.2 /= along);
    out
}

/// The part of the rim from `start` to `end`, in turns clockwise from the top.
fn arc(start: f32, end: f32) -> Option<tiny_skia::Path> {
    let rim = rim_points();
    let at = |turn: f32| {
        let t = if turn == 1.0 { 1.0 } else { turn.rem_euclid(1.0) };
        let i = rim.iter().position(|p| p.2 >= t).unwrap_or(rim.len() - 1).max(1);
        let (a, b) = (rim[i - 1], rim[i]);
        let k = if b.2 > a.2 { (t - a.2) / (b.2 - a.2) } else { 0.0 };
        (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k)
    };
    let mut pb = PathBuilder::new();
    let steps = ((end - start).abs() * 160.0).ceil().max(2.0) as usize;
    for i in 0..=steps {
        let (x, y) = at(start + (end - start) * i as f32 / steps as f32);
        if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
    }
    pb.finish()
}

/// Renders the icon. `inset` shrinks it inside the canvas (macOS icons use
/// a 824/1024 body with transparent margins; window icons use the full size).
pub fn render(size: u32, frame: Frame, inset: bool) -> Pixmap {
    let body = if inset { (size as f32 * 824.0 / 1024.0).round() as u32 } else { size };
    let tile = scaled(art(), body);
    let mut pm = Pixmap::new(size, size).expect("icon size");
    let off = (size - body) as f32 / 2.0;
    let c = size as f32 / 2.0;
    let unit = body as f32 / 100.0;
    let at = Transform::from_translate(off, off + frame.hop * unit).post_concat(Transform::from_rotate_at(frame.wobble, c, c));
    let quality = if frame.wobble == 0.0 { FilterQuality::Nearest } else { FilterQuality::Bilinear };
    pm.draw_pixmap(0, 0, tile.as_ref(), &PixmapPaint { quality, ..PixmapPaint::default() }, at, None);
    let lit = match frame.ring {
        Ring::Full => None,
        Ring::Progress(f) => Some((0.0, f.clamp(0.0, 1.0))),
        Ring::Spinner(t) => Some((t.fract(), t.fract() + 0.22)),
    };
    if let Some(p) = lit.filter(|(a, b)| b > a).and_then(|(a, b)| arc(a, b)) {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(LIT[0], LIT[1], LIT[2], 235));
        paint.anti_alias = true;
        let stroke = Stroke { width: RIM.2, line_cap: LineCap::Round, ..Stroke::default() };
        pm.stroke_path(&p, &paint, &stroke, Transform::from_scale(unit, unit).post_concat(at), None);
    }
    pm
}

/// Straight (non-premultiplied) RGBA bytes, as window-icon APIs expect.
pub fn rgba(pm: &Pixmap) -> Vec<u8> {
    pm.pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

pub fn png(size: u32, frame: Frame, inset: bool) -> Vec<u8> {
    render(size, frame, inset).encode_png().unwrap_or_default()
}

/// Animation frame for a scan in progress (`fraction` is `None` when unknown).
pub fn scanning_frame(fraction: Option<f32>, time: f32) -> Frame {
    Frame {
        ring: match fraction {
            Some(f) => Ring::Progress(f),
            None => Ring::Spinner(time * 0.6),
        },
        wobble: (time * 2.5).sin() * 2.5,
        hop: 0.0,
    }
}

/// Little hop when a scan completes (`t` seconds since completion, ~1.2 s long).
pub fn done_frame(t: f32) -> Frame {
    let k = (1.0 - t / 1.2).max(0.0);
    Frame { ring: Ring::Full, wobble: 0.0, hop: -((t * 9.0).sin().abs() * 3.0 * k) }
}

/// macOS `.icns`: PNG images under their type codes (read since macOS
/// 10.7), so it needs no `iconutil` and any platform can write it.
fn icns(master: &Pixmap) -> Vec<u8> {
    let entries: [(&[u8; 4], u32); 11] = [
        (b"icp4", 16),
        (b"icp5", 32),
        (b"ic11", 32),
        (b"icp6", 64),
        (b"ic12", 64),
        (b"ic07", 128),
        (b"ic08", 256),
        (b"ic13", 256),
        (b"ic09", 512),
        (b"ic14", 512),
        (b"ic10", 1024),
    ];
    let mut body = Vec::new();
    for (code, size) in entries {
        let img = inset(master, size).encode_png().unwrap_or_default();
        body.extend_from_slice(code);
        body.extend_from_slice(&(img.len() as u32 + 8).to_be_bytes());
        body.extend_from_slice(&img);
    }
    let mut out = b"icns".to_vec();
    out.extend_from_slice(&(body.len() as u32 + 8).to_be_bytes());
    out.extend_from_slice(&body);
    out
}

/// The master at `size` inside the macOS 824/1024 body.
fn inset(master: &Pixmap, size: u32) -> Pixmap {
    let body = (size as f32 * 824.0 / 1024.0).round() as u32;
    let mut pm = Pixmap::new(size, size).expect("icon size");
    let off = ((size - body) / 2) as i32;
    pm.draw_pixmap(off, off, scaled(master, body).as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    pm
}

/// Writes every icon file into `dir` from its master `icon-1024.png`: the
/// smaller PNGs, a Windows `.ico` and a macOS `.icns`.
pub fn write_assets(dir: &std::path::Path) -> std::io::Result<()> {
    let bad = |e: &dyn std::fmt::Display| std::io::Error::new(std::io::ErrorKind::InvalidData, format!("icon-1024.png: {e}"));
    let master = Pixmap::decode_png(&std::fs::read(dir.join("icon-1024.png"))?).map_err(|e| bad(&e))?;
    if master.width() != 1024 || master.height() != 1024 {
        return Err(bad(&"must be 1024×1024"));
    }
    let png_at = |s: u32| scaled(&master, s).encode_png().map_err(|e| bad(&e));
    for s in [16u32, 32, 48, 64, 128, 256, 512] {
        std::fs::write(dir.join(format!("icon-{s}.png")), png_at(s)?)?;
    }
    // .ico with embedded PNG images (supported since Windows Vista)
    let sizes = [16u32, 24, 32, 48, 64, 128, 256];
    let images = sizes.iter().map(|s| png_at(*s)).collect::<std::io::Result<Vec<_>>>()?;
    let mut ico = Vec::new();
    ico.extend_from_slice(&[0, 0, 1, 0]);
    ico.extend_from_slice(&(sizes.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * sizes.len() as u32;
    for (s, img) in sizes.iter().zip(&images) {
        let b = if *s >= 256 { 0 } else { *s as u8 };
        ico.extend_from_slice(&[b, b, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(img.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += img.len() as u32;
    }
    for img in &images {
        ico.extend_from_slice(img);
    }
    std::fs::write(dir.join("SquirrelDisk.ico"), ico)?;
    std::fs::write(dir.join("SquirrelDisk.icns"), icns(&master))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_all_states() {
        for f in [Frame::IDLE, scanning_frame(Some(0.4), 1.0), scanning_frame(None, 2.0), done_frame(0.3)] {
            for inset in [true, false] {
                let pm = render(64, f, inset);
                assert_eq!(pm.width(), 64);
                // the tile is opaque, the corner outside it transparent
                assert_eq!(pm.pixel(32, 32).unwrap().alpha(), 255);
                assert_eq!(pm.pixel(0, 0).unwrap().alpha(), 0);
            }
        }
    }

    #[test]
    fn progress_lights_the_rim() {
        // the top of the rim lights up once progress starts, the bottom only past half
        let px = |f: Frame, y: u32| render(200, f, false).pixel(100, y).unwrap().demultiply();
        let (top, bottom) = (6, 194);
        assert_ne!(px(scanning_frame(Some(0.3), 0.0), top), px(Frame::IDLE, top));
        assert_eq!(px(scanning_frame(Some(0.3), 0.0), bottom), px(Frame::IDLE, bottom));
        assert_ne!(px(scanning_frame(Some(0.6), 0.0), bottom), px(Frame::IDLE, bottom));
    }

    #[test]
    fn scaling_keeps_the_corners_clear() {
        for s in [16, 32, 48, 184, 256] {
            let pm = scaled(art(), s);
            assert_eq!((pm.width(), pm.height()), (s, s));
            assert_eq!(pm.pixel(0, 0).unwrap().alpha(), 0);
            assert_eq!(pm.pixel(s / 2, s / 2).unwrap().alpha(), 255);
        }
    }

    /// Every size is the same picture: orange squirrel, teal tile, even at 16 px.
    #[test]
    fn small_icons_show_the_squirrel() {
        for s in [16, 24, 32, 48, 256] {
            let pm = scaled(art(), s);
            let at = |x: f32, y: f32| pm.pixel((x * s as f32) as u32, (y * s as f32) as u32).unwrap().demultiply();
            let (fur, tile) = (at(0.46, 0.72), at(0.5, 0.9));
            assert!(fur.red() > 200 && fur.red() > fur.blue() + 100, "{s}: {fur:?}");
            assert!(tile.blue() > tile.red() + 40, "{s}: {tile:?}");
        }
    }

    #[test]
    fn rim_runs_once_round() {
        let rim = rim_points();
        assert!(rim.windows(2).all(|w| w[1].2 >= w[0].2));
        let at = |t: f32| *rim.iter().min_by(|a, b| (a.2 - t).abs().total_cmp(&(b.2 - t).abs())).unwrap();
        assert!(at(0.25).0 > 90.0 && at(0.5).1 > 90.0 && at(0.75).0 < 10.0);
    }

    #[test]
    fn icns_holds_every_size() {
        let i = icns(art());
        assert_eq!(&i[..4], b"icns");
        assert_eq!(u32::from_be_bytes(i[4..8].try_into().unwrap()) as usize, i.len());
        assert!(i.windows(4).any(|w| w == b"ic10"));
    }
}
