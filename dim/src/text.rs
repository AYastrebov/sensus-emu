//! Texts: the library's fonts (plain OpenType files inside Font items) and text styles (a font and a size in
//! pixels), drawn into a picture the size of the text's box. Read from the display's program: the style's size is
//! the em square in pixels; the box's corner is the node's origin; the first base line lies at ceil(yMax of the
//! font's head table, scaled) - 1; alignment 0, 1, 2 is start, middle, end inside the box, and without a box
//! width the middle is the node's own x. The glyph shapes are drawn by ab_glyph and placed one after the other,
//! not by the display's FreeType and HarfBuzz, so edges differ a little; cutting a text that is too long is not
//! done.
//! Layout of the items: read from the bytes.
use crate::assetlib::{Lib, Res};
use crate::bitmap::Image;
use ab_glyph::{point, Font, FontVec, ScaleFont};
use std::collections::HashMap;

pub const FONT: u32 = 0x2302;
pub const STYLE: u32 = 0x240f;

pub struct Fonts {
    lib: Option<Lib>,
    fonts: HashMap<String, Option<(FontVec, f32)>>,
}

/// how a text lies in its box: 0 at the start, 1 in the middle, 2 at the end
#[derive(Clone, Copy, Debug, Default)]
pub struct Place {
    pub w: f32,
    pub h: f32,
    pub across: u8,
    pub down: u8,
}

impl Fonts {
    pub fn new(lib: Option<Lib>) -> Fonts {
        Fonts {
            lib,
            fonts: HashMap::new(),
        }
    }
    pub fn there(&self) -> bool {
        self.lib.is_some()
    }
    /// the font and its highest point in font units
    fn font(&mut self, name: &str) -> Option<&(FontVec, f32)> {
        if !self.fonts.contains_key(name) {
            let f = self
                .lib
                .as_ref()
                .and_then(|l| l.item(FONT, name))
                .and_then(|d| {
                    let n = u32::from_le_bytes(d.get(16..20)?.try_into().ok()?) as usize;
                    let file = d.get(20..20 + n)?;
                    let be =
                        |o: usize| file.get(o..o + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
                    let be4 = |o: usize| {
                        file.get(o..o + 4)
                            .map(|b| u32::from_be_bytes(b.try_into().unwrap()) as usize)
                    };
                    let head = (0..be(4)? as usize)
                        .map(|i| 12 + 16 * i)
                        .find(|&r| file.get(r..r + 4) == Some(b"head"))
                        .and_then(|r| be4(r + 8))?;
                    let ymax = be(head + 42)? as i16 as f32;
                    Some((FontVec::try_from_vec(file.to_vec()).ok()?, ymax))
                });
            self.fonts.insert(name.to_string(), f);
        }
        self.fonts[name].as_ref()
    }

    /// What a text measures for the layout: how far the pen goes, and the style's height (ascent to descent).
    /// An empty text is -1 wide and 0 high (inferred in the ledger from a stored position).
    pub fn measure(&mut self, scenes: &Lib, style: &str, text: &str) -> (f32, f32) {
        if text.is_empty() {
            return (-1.0, 0.0);
        }
        let Some(d) = scenes.item(STYLE, style) else {
            return (-1.0, 0.0);
        };
        let u = |o: usize| {
            d.get(o..o + 4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                .unwrap_or(0)
        };
        let (font_name, px) = (scenes.name(u(40)), u(44) as f32);
        let Some((font, _)) = self.font(&font_name) else {
            return (-1.0, 0.0);
        };
        let sf =
            font.as_scaled(px * font.height_unscaled() / font.units_per_em().unwrap_or(1000.0));
        let (mut x, mut last) = (0.0f32, None);
        for ch in text.chars() {
            let id = font.glyph_id(ch);
            if let Some(l) = last {
                x += sf.kern(l, id);
            }
            x += sf.h_advance(id);
            last = Some(id);
        }
        (x.round(), (sf.ascent() - sf.descent()).round())
    }

    /// `style`: the item of the scenes' library (font name, pixels). The picture has the colour everywhere and the
    /// glyphs' coverage as alpha; None: nothing to draw.
    /// Returns the picture and how far it reaches left of and above the box's corner.
    pub fn draw(
        &mut self,
        scenes: &Lib,
        style: &str,
        text: &str,
        color: [f32; 4],
        place: Place,
    ) -> Res<Option<(Image, f32, f32)>> {
        if text.is_empty() {
            return Ok(None);
        }
        let d = scenes
            .item(STYLE, style)
            .ok_or(format!("no text style {style}"))?;
        let u = |o: usize| {
            d.get(o..o + 4)
                .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
                .unwrap_or(0)
        };
        let (font_name, px) = (scenes.name(u(40)), u(44) as f32);
        let (font, ymax) = self
            .font(&font_name)
            .ok_or(format!("no font {font_name}"))?;
        let em = font.units_per_em().unwrap_or(1000.0);
        // the style's pixels are the size of the em square (as FreeType takes them); ab_glyph wants the line's height
        let scale = px * font.height_unscaled() / em;
        let top = (ymax * px / em).ceil() - 1.0;
        let sf = font.as_scaled(scale);
        let (mut x, mut last, mut glyphs) = (0.0f32, None, vec![]);
        for ch in text.chars() {
            let id = font.glyph_id(ch);
            if let Some(l) = last {
                x += sf.kern(l, id);
            }
            glyphs.push((id, x));
            x += sf.h_advance(id);
            last = Some(id);
        }
        let width = x;
        let (bw, bh) = (place.w.max(0.0), place.h.max(0.0));
        let x0 = match place.across {
            1 if bw > 0.0 => (bw - width) / 2.0,
            1 => -width / 2.0,
            2 => bw - width,
            _ => 0.0,
        };
        let line = sf.height() + sf.line_gap();
        let y0 = top
            + match place.down {
                1 if bh > 0.0 => (bh - line) / 2.0,
                2 if bh > 0.0 => bh - line,
                _ => 0.0,
            };
        // a text may reach out of its box
        let (padx, pady) = (px.ceil() + width.ceil(), px.ceil());
        let mut im = Image::new(
            (bw.ceil() + 2.0 * padx) as usize,
            (bh.ceil().max(line.ceil()) + 2.0 * pady) as usize,
        );
        for p in im.px.iter_mut() {
            *p = [color[0], color[1], color[2], 0.0];
        }
        for (id, gx) in glyphs {
            let g = id.with_scale_and_position(scale, point(x0 + gx + padx, y0 + pady));
            if let Some(o) = font.outline_glyph(g) {
                let b = o.px_bounds();
                let (w, h) = (im.w as i32, im.h as i32);
                o.draw(|gx, gy, c| {
                    let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                    if px >= 0 && py >= 0 && px < w && py < h {
                        let p = &mut im.px[py as usize * w as usize + px as usize];
                        p[3] = (p[3] + c * color[3]).min(1.0);
                    }
                });
            }
        }
        Ok(Some((im, padx, pady)))
    }
}
