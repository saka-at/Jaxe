//! Cards: the layer's panels in the launcher's look (the shader progress at the top, the performance panel in the
//! corner, the screenshot note). A card is a rounded plate of the theme's colours with the ViCity mark, text in the
//! system's UI font ([`font::ui_glyph`]) and bars, laid out in pixels of a 1080-line picture at 96 DPI and drawn at a
//! scale ([`Card::raster`]).
//!
//! The colours are the launcher's theme as it passes it (`VICITY_THEME_ACCENT`, `VICITY_THEME_BG`, `#RRGGBB`), or its
//! default theme's (Purple) where they are not given ([`theme`]). A light background gets dark text.
//!
//! The plate is opaque, so the text reads on any picture behind it. Its corners are left out of the copy into the
//! back buffer ([`super::Picture::boxes`]): the picture shows around them.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use super::Picture;
use super::font::{self, Weight};

/// The launcher's colours as the cards use them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Theme {
    /// The theme's accent, and a second colour beside it for gradients (the accent turned 40 degrees of hue).
    pub(crate) accent: [u8; 3],
    pub(crate) accent2: [u8; 3],
    /// The accent as text on the plate: the accent, or nearer the ink where the accent would not read on the plate.
    pub(crate) accent_text: [u8; 3],
    pub(crate) plate: [u8; 3],
    pub(crate) edge: [u8; 3],
    pub(crate) track: [u8; 3],
    pub(crate) ink: [u8; 3],
    pub(crate) sub: [u8; 3],
    pub(crate) dim: [u8; 3],
    pub(crate) good: [u8; 3],
    pub(crate) warn: [u8; 3],
    pub(crate) bad: [u8; 3],
}

/// What the launcher passes for its default theme (Purple, `launch.rs` `theme_hex`).
const DEFAULT_ACCENT: [u8; 3] = [0xFF, 0xA8, 0x46];
const DEFAULT_BG: [u8; 3] = [0x3A, 0x1A, 0x5C];

/// The theme of this run, read once.
pub(crate) fn theme() -> &'static Theme {
    static THEME: OnceLock<Theme> = OnceLock::new();
    THEME.get_or_init(|| {
        Theme::of(
            std::env::var("VICITY_THEME_ACCENT").ok().as_deref().and_then(hex),
            std::env::var("VICITY_THEME_BG").ok().as_deref().and_then(hex),
        )
    })
}

/// `#RRGGBB` (the `#` optional).
pub(crate) fn hex(text: &str) -> Option<[u8; 3]> {
    let t = text.trim().trim_start_matches('#');
    if t.len() != 6 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(&t[at..at + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// `a` moved `t` of the way to `b`.
pub(crate) fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    std::array::from_fn(|n| (f32::from(a[n]) + (f32::from(b[n]) - f32::from(a[n])) * t).round().clamp(0.0, 255.0) as u8)
}

/// Relative luminance (WCAG), 0..1.
fn luminance(c: [u8; 3]) -> f32 {
    let lin = |v: u8| {
        let c = f32::from(v) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

fn contrast(a: [u8; 3], b: [u8; 3]) -> f32 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

/// `c` with its hue turned by `degrees`.
fn turn(c: [u8; 3], degrees: f32) -> [u8; 3] {
    let [r, g, b] = c.map(|v| f32::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-4 {
        return c;
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == r {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } * 60.0;
    let h = (h + degrees).rem_euclid(360.0) / 360.0;
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let channel = |t: f32| {
        let t = t.rem_euclid(1.0);
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    [channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0)].map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8)
}

/// `c`, or `c` moved toward `ink` in tenths until it has a contrast of 3 on `plate` (text in a colour of its own).
fn readable(c: [u8; 3], ink: [u8; 3], plate: [u8; 3]) -> [u8; 3] {
    if contrast(c, plate) >= 3.0 {
        return c;
    }
    let mut moved = c;
    for step in 1..=10 {
        moved = mix(c, ink, step as f32 / 10.0);
        if contrast(moved, plate) >= 3.0 {
            break;
        }
    }
    moved
}

impl Theme {
    /// Text in the colour `c` (a memory pool's), made readable on the plate: moved toward the text colour until it
    /// has a contrast of 3 (on a light theme's plate the pools' brighter colours come out darker).
    pub(crate) fn text_in(&self, c: [u8; 3]) -> [u8; 3] {
        readable(c, self.ink, self.plate)
    }

    /// The cards' colours from the launcher's accent and background (each its default when not given).
    pub(crate) fn of(accent: Option<[u8; 3]>, bg: Option<[u8; 3]>) -> Theme {
        let accent = accent.unwrap_or(DEFAULT_ACCENT);
        let bg = bg.unwrap_or(DEFAULT_BG);
        let light = luminance(bg) > 0.4;
        // The launcher's own text colours (style.css --ink, --sub, --dim), and darker ones on a light plate.
        let (ink, sub, dim) = if light {
            ([0x17, 0x14, 0x1D], [0x3E, 0x39, 0x4A], [0x5E, 0x58, 0x6E])
        } else {
            ([0xF5, 0xF3, 0xF8], [0xC4, 0xBE, 0xD0], [0x9C, 0x94, 0xAC])
        };
        let plate = if light { mix(bg, [255; 3], 0.55) } else { mix(bg, [0; 3], 0.30) };
        let accent_text = readable(accent, ink, plate);
        let (good, warn, bad) = if light {
            ([0x12, 0x7A, 0x55], [0x9A, 0x5B, 0x00], [0xC2, 0x26, 0x38])
        } else {
            ([0x5E, 0xDB, 0xAB], [0xFF, 0xBD, 0x5C], [0xFF, 0x5D, 0x6C])
        };
        Theme {
            accent,
            accent2: turn(accent, -40.0),
            accent_text,
            plate,
            edge: mix(plate, ink, 0.12),
            track: mix(plate, ink, 0.14),
            ink,
            sub,
            dim,
            good,
            warn,
            bad,
        }
    }
}

/// How a run of text stands at its point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Align {
    Left,
    Right,
}

/// A piece of a line of text: its own size (pixels to the em), weight and colour.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Piece {
    pub(crate) text: String,
    pub(crate) size: f32,
    pub(crate) weight: Weight,
    pub(crate) colour: [u8; 3],
}

pub(crate) fn piece(text: impl Into<String>, size: f32, weight: Weight, colour: [u8; 3]) -> Piece {
    Piece { text: text.into(), size, weight, colour }
}

/// How a shape is filled: one colour, or a gradient from its left to its right.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Fill {
    Solid([u8; 3]),
    Across([u8; 3], [u8; 3]),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Item {
    /// A rectangle with rounded corners (`r`, at most half its height).
    Rect { x: f32, y: f32, w: f32, h: f32, r: f32, fill: Fill },
    /// A line of pieces on one baseline at `y`, starting (`Left`) or ending (`Right`) at `x`; cut with an
    /// ellipsis to `max` wide when it is wider (`max` 0: not cut).
    Text { x: f32, y: f32, align: Align, max: f32, pieces: Vec<Piece> },
    /// The ViCity mark, `size` square, its corner at (`x`, `y`).
    Mark { x: f32, y: f32, size: f32 },
    /// Bars standing on the bottom of the box, the newest at the right: each's height (0..1 of the box's) and colour.
    Bars { x: f32, y: f32, w: f32, h: f32, bars: Vec<(f32, [u8; 3])> },
}

/// A card: its size and what is drawn on its plate, in pixels of a 1080-line picture.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Card {
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) items: Vec<Item>,
}

/// The plate's corner radius and the accent line along its top.
const RADIUS: f32 = 10.0;
const ACCENT_LINE: f32 = 2.0;

/// Pixels of text a piece takes at scale `s`: the sum of its characters' advances.
fn piece_width(p: &Piece, s: f32) -> f32 {
    let px = (p.size * s).round().max(1.0) as u32;
    p.text.chars().map(|c| advance(c, px, p.weight)).sum()
}

/// The width a line of `pieces` takes in the layout's pixels (at scale 1), for laying a card out around its text.
pub(crate) fn text_width(pieces: &[Piece]) -> f32 {
    pieces.iter().map(|p| piece_width(p, 1.0)).sum()
}

fn advance(c: char, px: u32, weight: Weight) -> f32 {
    match font::ui_glyph(c, px, weight) {
        Some(g) => g.advance,
        None => fallback_k(px) * super::CELL_W as f32,
    }
}

/// The overlay's own glyphs where the system draws no text: the scale that makes their capitals about as tall as
/// the UI font's at `px` to the em (seven-tenths of it, over the 14 smoothed rows above the baseline).
fn fallback_k(px: u32) -> f32 {
    px as f32 * 0.7 / 14.0
}

impl Card {
    /// The card drawn at scale `s` (picture pixels to one of the layout's).
    pub(crate) fn raster(&self, s: f32) -> Picture {
        let theme = theme();
        let width = (self.width * s).round().max(1.0) as u32;
        let height = (self.height * s).round().max(1.0) as u32;
        let mut c = Canvas { width, height, pixels: vec![theme.plate; (width * height) as usize] };
        let r = (RADIUS * s).round().max(2.0);
        // The plate's edge: a line of a pixel (more at a large scale) inside its border, and the accent along its top.
        let line = s.round().max(1.0);
        c.round_rect(0.0, 0.0, width as f32, height as f32, r, Fill::Solid(theme.edge), 1.0);
        c.round_rect(line, line, width as f32 - 2.0 * line, height as f32 - 2.0 * line, (r - line).max(0.0), Fill::Solid(theme.plate), 1.0);
        let accent_h = (ACCENT_LINE * s).round().max(1.0);
        c.clip_top(r, accent_h, Fill::Across(theme.accent2, theme.accent));
        for item in &self.items {
            match item {
                Item::Rect { x, y, w, h, r, fill } => c.round_rect(x * s, y * s, w * s, h * s, (r * s).min(h * s / 2.0), *fill, 1.0),
                Item::Text { x, y, align, max, pieces } => c.text(x * s, y * s, *align, max * s, pieces, s),
                Item::Mark { x, y, size } => c.mark((x * s).round() as i32, (y * s).round() as i32, (size * s).round().max(4.0) as u32),
                Item::Bars { x, y, w, h, bars } => c.bars(x * s, y * s, w * s, h * s, bars, s),
            }
        }
        let boxes = plate_boxes(width, height, r);
        Picture { width, height, pixels: c.pixels, boxes }
    }
}

/// The parts of a `width` x `height` plate with corners of radius `r` to copy: a box for each row of the corners
/// (each row's pixels whose middle is inside the corner's circle) and one for the rows between.
pub(crate) fn plate_boxes(width: u32, height: u32, r: f32) -> Vec<[u32; 4]> {
    let ri = (r.ceil() as u32).min(height / 2);
    let inset = |row: u32| -> u32 {
        // Distance of the row's middle from the corner circle's centre, up or down.
        let dy = r - (row as f32 + 0.5);
        if dy <= 0.0 {
            return 0;
        }
        let dx = (r * r - dy * dy).max(0.0).sqrt();
        // The first pixel whose middle is right of the circle's edge.
        (r - dx - 0.5).ceil().max(0.0) as u32
    };
    let mut boxes = Vec::with_capacity(2 * ri as usize + 1);
    for row in 0..ri {
        let i = inset(row).min(width / 2);
        boxes.push([i, row, width - i, row + 1]);
    }
    if height > 2 * ri {
        boxes.push([0, ri, width, height - ri]);
    }
    for row in (0..ri).rev() {
        let i = inset(row).min(width / 2);
        boxes.push([i, height - 1 - row, width - i, height - row]);
    }
    // Rows of the same span one after another are one box.
    let mut merged: Vec<[u32; 4]> = Vec::with_capacity(boxes.len());
    for b in boxes {
        match merged.last_mut() {
            Some(last) if last[0] == b[0] && last[2] == b[2] && last[3] == b[1] => last[3] = b[3],
            _ => merged.push(b),
        }
    }
    merged
}

struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<[u8; 3]>,
}

impl Canvas {
    fn blend(&mut self, x: i32, y: i32, colour: [u8; 3], cover: f32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 || cover <= 0.0 {
            return;
        }
        let at = (y as u32 * self.width + x as u32) as usize;
        self.pixels[at] = if cover >= 1.0 { colour } else { mix(self.pixels[at], colour, cover) };
    }

    /// A rounded rectangle, smoothed at its edge.
    #[allow(clippy::too_many_arguments)]
    fn round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, fill: Fill, alpha: f32) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
        let (cx, cy, hx, hy) = (x + w / 2.0, y + h / 2.0, w / 2.0 - r, h / 2.0 - r);
        let (x0, y0) = (x.floor().max(0.0) as i32, y.floor().max(0.0) as i32);
        let (x1, y1) = ((x + w).ceil().min(self.width as f32) as i32, (y + h).ceil().min(self.height as f32) as i32);
        for py in y0..y1 {
            for px in x0..x1 {
                // The signed distance from the pixel's middle to the rounded rectangle's edge.
                let (qx, qy) = ((px as f32 + 0.5 - cx).abs() - hx, (py as f32 + 0.5 - cy).abs() - hy);
                let outside = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - r;
                let cover = (0.5 - outside).clamp(0.0, 1.0) * alpha;
                if cover > 0.0 {
                    let colour = match fill {
                        Fill::Solid(c) => c,
                        Fill::Across(a, b) => mix(a, b, ((px as f32 + 0.5 - x) / w).clamp(0.0, 1.0)),
                    };
                    self.blend(px, py, colour, cover);
                }
            }
        }
    }

    /// The accent line along the plate's top, inside its rounded corners: the rows under `h` whose span the corner
    /// circle (radius `r`) leaves.
    fn clip_top(&mut self, r: f32, h: f32, fill: Fill) {
        let w = self.width as f32;
        for py in 0..(h as i32).min(self.height as i32) {
            let dy = r - (py as f32 + 0.5);
            let inset = if dy > 0.0 { r - (r * r - dy * dy).max(0.0).sqrt() } else { 0.0 };
            for px in inset.ceil() as i32..(w - inset).floor() as i32 {
                let colour = match fill {
                    Fill::Solid(c) => c,
                    Fill::Across(a, b) => mix(a, b, (px as f32 + 0.5) / w),
                };
                self.blend(px, py, colour, 1.0);
            }
        }
    }

    fn text(&mut self, x: f32, baseline: f32, align: Align, max: f32, pieces: &[Piece], s: f32) {
        let mut pieces: Vec<Piece> = pieces.to_vec();
        let total = |ps: &[Piece]| ps.iter().map(|p| piece_width(p, s)).sum::<f32>();
        if max > 0.0 && total(&pieces) > max {
            // Characters off the end, and an ellipsis, until the line fits.
            while let Some(last) = pieces.last_mut() {
                if last.text.ends_with('\u{2026}') {
                    last.text.pop();
                }
                if last.text.pop().is_none() {
                    pieces.pop();
                    continue;
                }
                last.text = format!("{}\u{2026}", last.text.trim_end());
                if total(&pieces) <= max {
                    break;
                }
            }
        }
        let width = total(&pieces);
        let mut pen = match align {
            Align::Left => x,
            Align::Right => x - width,
        };
        let base = baseline.round() as i32;
        for p in &pieces {
            let px = (p.size * s).round().max(1.0) as u32;
            for c in p.text.chars() {
                if c == ' ' {
                    pen += advance(c, px, p.weight);
                    continue;
                }
                match font::ui_glyph(c, px, p.weight) {
                    Some(g) => {
                        let gx = pen.round() as i32 + g.left;
                        let gy = base - g.ascent;
                        for yy in 0..g.height {
                            for xx in 0..g.width {
                                let a = g.mask[(yy * g.width + xx) as usize];
                                if a > 0 {
                                    self.blend(gx + xx as i32, gy + yy as i32, p.colour, f32::from(a) / 255.0);
                                }
                            }
                        }
                        pen += g.advance;
                    }
                    None => {
                        // The overlay's own glyphs, 14 smoothed rows above the baseline.
                        let k = fallback_k(px);
                        let shape = super::glyph_cover(if c.is_ascii() { c } else { '?' }, k);
                        let (gx, gy) = (pen.round() as i32, base - (14.0 * k).round() as i32);
                        let rows = (super::GLYPH_H as f32 * k).ceil() as i32 + 1;
                        for yy in 0..rows {
                            for xx in 0..shape.width as i32 {
                                self.blend(gx + xx, gy + yy, p.colour, shape.at(xx as usize, yy as usize));
                            }
                        }
                        pen += k * super::CELL_W as f32;
                    }
                }
            }
        }
    }

    fn bars(&mut self, x: f32, y: f32, w: f32, h: f32, bars: &[(f32, [u8; 3])], s: f32) {
        // Two pixels of bar and one of gap before scaling, whole pixels after.
        let bar = (2.0 * s).round().max(1.0) as i32;
        let gap = s.round().max(1.0) as i32;
        let (x0, x1, bottom) = (x.round() as i32, (x + w).round() as i32, (y + h).round() as i32);
        let shown = (((x1 - x0) / (bar + gap)).max(0) as usize).min(bars.len());
        let mut px = x1 - shown as i32 * (bar + gap);
        for &(tall, colour) in &bars[bars.len() - shown..] {
            let top = bottom - (tall.clamp(0.0, 1.0) * h).round().max(1.0) as i32;
            for yy in top..bottom {
                for xx in px..px + bar {
                    self.blend(xx, yy, colour, 1.0);
                }
            }
            px += bar + gap;
        }
    }

    fn mark(&mut self, x: i32, y: i32, size: u32) {
        let mark = mark_picture(size);
        for yy in 0..size {
            for xx in 0..size {
                let [r, g, b, a] = mark[(yy * size + xx) as usize];
                if a > 0.0 {
                    // Premultiplied: back to straight colour for the blend.
                    let colour = [r / a, g / a, b / a].map(|v| (v * 255.0).round().clamp(0.0, 255.0) as u8);
                    self.blend(x + xx as i32, y + yy as i32, colour, a);
                }
            }
        }
    }
}

/// The ViCity mark (`docs/assets/logo.svg`) at `size` pixels square in the theme's gradient, as premultiplied RGBA
/// in 0..1; kept per size.
fn mark_picture(size: u32) -> Arc<Vec<[f32; 4]>> {
    static MARKS: OnceLock<Mutex<HashMap<u32, Arc<Vec<[f32; 4]>>>>> = OnceLock::new();
    let marks = MARKS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(hit) = marks.lock().unwrap_or_else(|e| e.into_inner()).get(&size) {
        return hit.clone();
    }
    let theme = theme();
    let k = size as f32 / 1024.0;
    let tile = cover(&[superellipse(512.0)], size, k);
    let inner = cover(&[superellipse(508.0)], size, k);
    let glyphs = cover(&MARK_SHAPES.map(|p| p.to_vec()), size, k);
    let mut out = vec![[0.0f32; 4]; (size * size) as usize];
    let over = |under: [f32; 4], colour: [u8; 3], a: f32| -> [f32; 4] {
        let c = colour.map(|v| f32::from(v) / 255.0);
        [c[0] * a + under[0] * (1.0 - a), c[1] * a + under[1] * (1.0 - a), c[2] * a + under[2] * (1.0 - a), a + under[3] * (1.0 - a)]
    };
    for yy in 0..size {
        for xx in 0..size {
            let i = (yy * size + xx) as usize;
            let (u, v) = ((xx as f32 + 0.5) / k, (yy as f32 + 0.5) / k);
            let gradient = mix(theme.accent2, theme.accent, ((u + v) / 2048.0).clamp(0.0, 1.0));
            let mut p = over([0.0; 4], gradient, tile[i]);
            p = over(p, [255; 3], tile[i] * 0.18 * (1.0 - v / 563.0).max(0.0));
            p = over(p, [0x14, 0x10, 0x1A], glyphs[i]);
            p = over(p, [255; 3], (tile[i] - inner[i]).max(0.0) * 0.16);
            out[i] = p;
        }
    }
    let out = Arc::new(out);
    marks.lock().unwrap_or_else(|e| e.into_inner()).insert(size, out.clone());
    out
}

/// The mark's V (two halves split by the stencil seam) and I, on its 1024 square.
const MARK_SHAPES: [[(f32, f32); 4]; 3] = [
    [(178.24, 274.56), (328.32, 274.56), (408.96, 440.32), (408.96, 749.44)],
    [(666.56, 274.56), (516.48, 274.56), (435.84, 440.32), (435.84, 749.44)],
    [(713.60, 274.56), (845.76, 274.56), (845.76, 749.44), (713.60, 749.44)],
];

/// The mark's tile: |x|^5 + |y|^5 = 1 around the 1024 square's middle, `radius` across.
fn superellipse(radius: f32) -> Vec<(f32, f32)> {
    (0..128)
        .map(|i| {
            let a = i as f32 * std::f32::consts::TAU / 128.0;
            let (s, c) = a.sin_cos();
            (512.0 + radius * c.signum() * c.abs().powf(0.4), 512.0 + radius * s.signum() * s.abs().powf(0.4))
        })
        .collect()
}

/// How much of each of `size` x `size` pixels the union of `polygons` (non-zero winding, on a square `k` pixels to
/// one of its units) covers: eight rows a pixel, exact across.
fn cover(polygons: &[Vec<(f32, f32)>], size: u32, k: f32) -> Vec<f32> {
    const SUB: u32 = 8;
    let mut edges = Vec::new();
    for poly in polygons {
        for i in 0..poly.len() {
            let ((x0, y0), (x1, y1)) = (poly[i], poly[(i + 1) % poly.len()]);
            if y0 == y1 {
                continue;
            }
            let (wind, (xa, ya), (xb, yb)) = if y1 > y0 { (1, (x0, y0), (x1, y1)) } else { (-1, (x1, y1), (x0, y0)) };
            edges.push((ya * k, yb * k, xa * k, (xb - xa) / (yb - ya), wind));
        }
    }
    let n = size as usize;
    let mut out = vec![0.0f32; n * n];
    let mut acc = vec![0.0f32; n + 1];
    let mut xs: Vec<(f32, i32)> = Vec::new();
    for py in 0..n {
        acc.iter_mut().for_each(|a| *a = 0.0);
        for sub in 0..SUB {
            let y = py as f32 + (sub as f32 + 0.5) / SUB as f32;
            xs.clear();
            xs.extend(edges.iter().filter(|e| e.0 <= y && y < e.1).map(|e| (e.2 + (y - e.0) * e.3, e.4)));
            xs.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut wind = 0;
            for i in 0..xs.len().saturating_sub(1) {
                wind += xs[i].1;
                if wind != 0 {
                    let (a, b) = (xs[i].0.max(0.0), xs[i + 1].0.min(n as f32));
                    if b > a {
                        let (ia, ib) = (a as usize, b as usize);
                        if ia == ib {
                            acc[ia] += b - a;
                        } else {
                            acc[ia] += (ia + 1) as f32 - a;
                            for v in &mut acc[ia + 1..ib] {
                                *v += 1.0;
                            }
                            if ib < n {
                                acc[ib] += b - ib as f32;
                            }
                        }
                    }
                }
            }
        }
        for px in 0..n {
            out[py * n + px] = (acc[px] / SUB as f32).min(1.0);
        }
    }
    out
}

/// Writes `picture` as a 24-bit BMP onto a background of `bg` (its boxes drawn, the rest the background), for the
/// look's previews (`VICITY_CARD_PREVIEW`).
#[cfg(test)]
pub(crate) fn write_bmp(picture: &Picture, bg: [u8; 3], path: &std::path::Path) {
    let (w, h) = (picture.width + 40, picture.height + 40);
    let mut px = vec![bg; (w * h) as usize];
    let whole = [[0, 0, picture.width, picture.height]];
    let boxes: &[[u32; 4]] = if picture.boxes.is_empty() { &whole } else { &picture.boxes };
    for &[x0, y0, x1, y1] in boxes {
        for y in y0..y1 {
            for x in x0..x1 {
                px[((y + 20) * w + x + 20) as usize] = picture.pixels[(y * picture.width + x) as usize];
            }
        }
    }
    let row = (w * 3).next_multiple_of(4);
    let mut out = Vec::new();
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(54 + row * h).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(-(h as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    for y in 0..h {
        let start = out.len();
        for x in 0..w {
            let [r, g, b] = px[(y * w + x) as usize];
            out.extend_from_slice(&[b, g, r]);
        }
        out.resize(start + row as usize, 0);
    }
    std::fs::write(path, out).expect("preview written");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_defaults_are_the_launchers_default() {
        let t = Theme::of(None, None);
        assert_eq!(t.accent, DEFAULT_ACCENT);
        assert_eq!(t, Theme::of(hex("#FFA846"), hex("#3A1A5C")));
        // A dark theme has light text; a light one dark text, and an accent that still reads.
        assert!(luminance(t.ink) > 0.8);
        let light = Theme::of(hex("#CBD5E1"), hex("#F4F4F6"));
        assert!(luminance(light.ink) < 0.05);
        assert!(contrast(light.accent_text, light.plate) >= 3.0);
        assert_eq!(hex("12ab"), None);
        assert_eq!(hex(" #0a0B0c "), Some([10, 11, 12]));
    }

    #[test]
    fn turned_hue_keeps_greys_and_moves_colours() {
        assert_eq!(turn([128, 128, 128], -40.0), [128, 128, 128]);
        assert_eq!(turn([255, 0, 0], 120.0), [0, 255, 0]);
    }

    #[test]
    fn plate_boxes_cover_the_plate_once_and_leave_the_corners() {
        let (w, h) = (300u32, 120u32);
        let boxes = plate_boxes(w, h, 10.0);
        let mut seen = vec![0u8; (w * h) as usize];
        for [x0, y0, x1, y1] in &boxes {
            assert!(x0 < x1 && y0 < y1 && *x1 <= w && *y1 <= h);
            for y in *y0..*y1 {
                for x in *x0..*x1 {
                    seen[(y * w + x) as usize] += 1;
                }
            }
        }
        assert!(seen.iter().all(|&n| n <= 1));
        assert_eq!(seen[0], 0, "the corner is left out");
        assert_eq!(seen[(5 * w + 150) as usize], 1);
        assert_eq!(seen[(60 * w) as usize], 1, "the middle rows are whole");
        assert!(boxes.len() <= 2 * 10 + 1);
    }

    #[test]
    fn the_mark_is_covered_in_its_middle_and_empty_at_its_corner() {
        let c = cover(&[superellipse(512.0)], 32, 32.0 / 1024.0);
        assert!(c[16 * 32 + 16] > 0.99);
        assert!(c[0] < 0.01);
    }
}
