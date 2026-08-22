//! Text rendering with ab_glyph + fontdb (system fonts, CJK-capable).
//!
//! Replaces the reference `textToCanvas`: multi-line word-wrapped text drawn
//! centered inside the content box, on the label's grayscale canvas.

use ab_glyph::{Font as _, FontArc, FontVec, Glyph, PxScale, ScaleFont as _};

use crate::error::{Error, Result};
use crate::image::Canvas;

/// Fallback families when the requested one is missing (macOS-first order,
/// covering CJK).
const FALLBACK_FAMILIES: &[&str] = &[
    "PingFang SC",
    "Noto Sans CJK SC",
    "Arial Unicode MS",
    "Helvetica Neue",
    "Helvetica",
    "Arial",
    "DejaVu Sans",
    "Liberation Sans",
];

pub struct Font {
    font: FontArc,
}

impl Font {
    /// Load the font by name, falling back through the default family list.
    pub fn load(family: &str, _bold: bool) -> Result<Self> {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let mut candidates: Vec<&str> = Vec::new();
        if !family.trim().is_empty() {
            candidates.push(family.trim());
        }
        candidates.extend_from_slice(FALLBACK_FAMILIES);

        let mut face_id = None;
        for name in &candidates {
            face_id = db.query(&fontdb::Query {
                families: &[fontdb::Family::Name(name)],
                ..Default::default()
            });
            if face_id.is_some() {
                break;
            }
        }
        // Last resort: any sans-serif font.
        let face_id = face_id.or_else(|| {
            db.query(&fontdb::Query {
                families: &[fontdb::Family::SansSerif],
                ..Default::default()
            })
        });
        let face_id = face_id.ok_or_else(|| Error::Font("no usable system font found".into()))?;

        let face = db
            .face(face_id)
            .ok_or_else(|| Error::Font("font face not found".into()))?;
        let bytes: Vec<u8> = match &face.source {
            fontdb::Source::Binary(data) => data.as_ref().as_ref().to_vec(),
            fontdb::Source::SharedFile(_path, data) => data.as_ref().as_ref().to_vec(),
            fontdb::Source::File(path) => std::fs::read(path)
                .map_err(|e| Error::Font(format!("failed to read font file: {e}")))?,
        };
        let parsed = FontVec::try_from_vec_and_index(bytes, face.index)
            .map_err(|e| Error::Font(format!("failed to parse font: {e}")))?;
        Ok(Self {
            font: FontArc::new(parsed),
        })
    }

    /// Draw `text` centered inside `box_` (x, y, w, h), word-wrapping to the
    /// box width. Multi-line text splits on `\n`.
    pub fn draw_text(
        &self,
        canvas: &mut Canvas,
        text: &str,
        px_size: f32,
        box_: (u32, u32, u32, u32),
        uppercase: bool,
    ) {
        if text.is_empty() {
            return;
        }
        let (bx, by, bw, bh) = box_;
        let size = px_size.max(1.0);
        let scaled = self.font.as_scaled(PxScale::from(size));
        let line_h = scaled.ascent() - scaled.descent() + scaled.line_gap();
        if line_h <= 0.0 {
            return;
        }

        let text = if uppercase {
            text.to_uppercase()
        } else {
            text.to_string()
        };
        let lines = wrap_lines(&scaled, &text, bw as f32);

        let total_h = line_h * lines.len() as f32;
        let mut baseline = by as f32 + (bh as f32 - total_h) / 2.0 + scaled.ascent();
        for line in &lines {
            let line_w: f32 = line.iter().map(|(_, adv)| *adv).sum();
            let mut pen_x = bx as f32 + (bw as f32 - line_w) / 2.0;
            for (gid, advance) in line {
                let glyph = Glyph {
                    id: *gid,
                    scale: PxScale::from(size),
                    position: ab_glyph::Point {
                        x: pen_x,
                        y: baseline,
                    },
                };
                if let Some(outline) = scaled.outline_glyph(glyph) {
                    // ab_glyph: closure pixel (cx, cy) is relative to the
                    // glyph's bounding box; `bounds.min` already includes the
                    // pen position (the glyph was positioned at pen_x/baseline).
                    let bounds = outline.px_bounds();
                    outline.draw(|cx, cy, cov| {
                        let px_x = bounds.min.x + cx as f32;
                        let px_y = bounds.min.y + cy as f32;
                        if px_x >= 0.0 && px_y >= 0.0 {
                            canvas.darken(px_x as u32, px_y as u32, cov);
                        }
                    });
                }
                pen_x += advance;
            }
            baseline += line_h;
        }
    }
}

/// Greedy word wrap; returns per-line glyph ids + advances.
fn wrap_lines(
    scaled: &ab_glyph::PxScaleFont<&FontArc>,
    text: &str,
    max_w: f32,
) -> Vec<Vec<(ab_glyph::GlyphId, f32)>> {
    let mut lines: Vec<Vec<(ab_glyph::GlyphId, f32)>> = Vec::new();
    let mut current: Vec<(ab_glyph::GlyphId, f32)> = Vec::new();
    let mut current_w = 0.0f32;

    let flush = |lines: &mut Vec<Vec<(ab_glyph::GlyphId, f32)>>, current: &mut Vec<_>| {
        if !current.is_empty() {
            lines.push(std::mem::take(current));
        }
    };

    for physical in text.split_inclusive('\n') {
        let is_break = physical.ends_with('\n');
        let word = physical.trim_end_matches('\n');
        // Measure the full word (spaces count as part of layout).
        let mut word_adv = 0.0f32;
        let mut glyphs: Vec<(ab_glyph::GlyphId, f32)> = Vec::new();
        for ch in word.chars() {
            let gid = scaled.glyph_id(ch);
            let adv = scaled.h_advance(gid);
            word_adv += adv;
            glyphs.push((gid, adv));
        }
        if current_w + word_adv > max_w && !current.is_empty() {
            flush(&mut lines, &mut current);
            current_w = 0.0;
        }
        current.extend(glyphs);
        current_w += word_adv;
        if is_break {
            flush(&mut lines, &mut current);
            current_w = 0.0;
        }
    }
    flush(&mut lines, &mut current);
    if lines.is_empty() {
        lines.push(Vec::new());
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_text_into_canvas() {
        let font = Font::load("", false).expect("system fonts should exist");
        let mut canvas = Canvas::new(300, 90);
        font.draw_text(&mut canvas, "Hello 世界", 24.0, (20, 20, 260, 50), false);
        let ink = canvas.data.iter().filter(|v| **v < 255).count();
        assert!(ink > 0, "expected some ink pixels, got {ink}");
    }

    #[test]
    fn empty_text_draws_nothing() {
        let font = Font::load("", false).unwrap();
        let mut canvas = Canvas::new(80, 30);
        font.draw_text(&mut canvas, "", 24.0, (0, 0, 80, 30), false);
        assert!(canvas.data.iter().all(|v| *v == 255));
    }
}
