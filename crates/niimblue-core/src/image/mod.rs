//! Label image pipeline.
//!
//! Two stages, mirroring the reference `ImageEncoder`:
//!
//! 1. [`render`] — build a grayscale label bitmap from the content (text /
//!    image / QR / barcode) at the configured dots-per-mm.
//! 2. [`rasterize`] — apply post-processing (dither) and encode the binary
//!    bitmap into printer row parts ([`raster`]).
//!
//! The raw grayscale canvas is kept around by callers that want a preview.

pub mod barcode;
pub mod dither;
pub mod qr;
pub mod raster;
pub mod text;

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::model::{PostProcess, PrintDirection};

pub use raster::EncodedImage;

/// Grayscale brush: white label, dark pixels at 0..255.
#[derive(Debug, Clone)]
pub struct Canvas {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![255; (width as usize) * (height as usize)],
        }
    }

    /// Darken a pixel: `coverage` in `0.0..=1.0`, 1.0 = solid ink. Existing
    /// darker pixels win (monotone min blend).
    #[inline]
    pub fn darken(&mut self, x: u32, y: u32, coverage: f32) {
        if x >= self.width || y >= self.height {
            return;
        }
        let v = (255.0 * (1.0 - coverage.clamp(0.0, 1.0))) as u8;
        let px = &mut self.data[y as usize * self.width as usize + x as usize];
        if v < *px {
            *px = v;
        }
    }
}

/// How content is scaled to the label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FitMode {
    /// Preserve aspect ratio and center inside the content box (default).
    Fit,
    /// Stretch to fill the content box.
    Stretch,
}

/// QR code rendering options.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct QrContent {
    pub data: String,
    /// Side length in mm; `None` = fill the label.
    pub size_mm: Option<f32>,
    /// Quiet zone in mm (default 2.0).
    pub margin_mm: f32,
    pub error_level: QrErrorLevel,
}

impl Default for QrContent {
    fn default() -> Self {
        Self {
            data: String::new(),
            size_mm: None,
            margin_mm: 2.0,
            error_level: QrErrorLevel::M,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QrErrorLevel {
    L,
    M,
    Q,
    H,
}

/// 1D barcode rendering options.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BarcodeContent {
    pub data: String,
    pub kind: BarcodeKind,
    /// Barcode height in mm; `None` = use 60% of the label height.
    pub height_mm: Option<f32>,
    /// Module width per bar in mm.
    pub module_mm: f32,
}

impl Default for BarcodeContent {
    fn default() -> Self {
        Self {
            data: String::new(),
            kind: BarcodeKind::Code128,
            height_mm: None,
            module_mm: 0.25,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BarcodeKind {
    Code128,
    Code39,
    Ean13,
}

/// Text rendering options.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TextContent {
    pub text: String,
    /// Font size in mm (default 4.0).
    pub size_mm: f32,
    /// Preferred font family name; falls back to a sane default.
    pub family: String,
    /// Bold weight.
    pub bold: bool,
    /// Uppercase transform (like the official app's "AB" switch).
    pub uppercase: bool,
}

impl Default for TextContent {
    fn default() -> Self {
        Self {
            text: String::new(),
            size_mm: 4.0,
            family: String::new(),
            bold: false,
            uppercase: false,
        }
    }
}

/// Raster image (PNG / JPEG / BMP bytes).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageContent {
    /// Encoded file bytes (PNG / JPEG / BMP).
    pub data: Vec<u8>,
    pub fit: FitMode,
}

impl Default for ImageContent {
    fn default() -> Self {
        Self {
            data: Vec::new(),
            fit: FitMode::Fit,
        }
    }
}

/// What to print on the label.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Content {
    Text(TextContent),
    Image(ImageContent),
    Qr(QrContent),
    Barcode(BarcodeContent),
    Empty,
}

/// Label geometry in mm + print head density.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LabelSpec {
    pub width_mm: f32,
    pub height_mm: f32,
    pub direction: PrintDirection,
    pub dpmm: f32,
}

/// Rasterization options.
#[derive(Debug, Clone, Copy)]
pub struct RasterOptions {
    /// Margin around the content box in mm.
    pub margin_mm: f32,
    pub post_process: PostProcess,
    pub threshold: u8,
}

impl Default for RasterOptions {
    fn default() -> Self {
        Self {
            margin_mm: 2.0,
            post_process: PostProcess::Threshold,
            threshold: 128,
        }
    }
}

fn dots(mm: f32, dpmm: f32) -> u32 {
    ((mm * dpmm).round() as i64).max(0) as u32
}

/// Round the label side that becomes the print head sweep to a whole byte
/// (the packet protocol works in 8-pixel bytes).
fn dot_page(mm: f32, dpmm: f32) -> u32 {
    let d = dots(mm, dpmm);
    d.div_ceil(8) * 8
}

/// Full pipeline: content → gray canvas → dither → encoded rows.
pub fn rasterize(
    content: &Content,
    spec: &LabelSpec,
    check: raster::CheckMode,
    options: &RasterOptions,
) -> Result<EncodedImage> {
    let (canvas_w, canvas_h) = (
        dot_page(spec.width_mm, spec.dpmm),
        dot_page(spec.height_mm, spec.dpmm),
    );
    let mut canvas = Canvas::new(canvas_w, canvas_h);
    draw_content(&mut canvas, content, spec, options)?;
    dither::apply(
        &mut canvas.data,
        canvas.width,
        canvas.height,
        options.post_process,
        options.threshold,
    )?;
    raster::encode(
        &canvas.data,
        canvas.width as usize,
        canvas.height as usize,
        spec.direction,
        check,
    )
}

/// Render the content to a PNG preview bytes — what the label will look like
/// (white paper, dark ink) using the same draw path as real printing, without
/// dithering. Used by the UI for the before-print preview.
pub fn preview_png(content: &Content, spec: &LabelSpec) -> Result<Vec<u8>> {
    let (w, h) = (
        dot_page(spec.width_mm, spec.dpmm),
        dot_page(spec.height_mm, spec.dpmm),
    );
    let mut canvas = Canvas::new(w, h);
    draw_content(&mut canvas, content, spec, &RasterOptions::default())?;

    // Grayscale (1 byte/px) → RGBA.
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for px in &canvas.data {
        let p = *px;
        rgba.extend_from_slice(&[p, p, p, 255]);
    }
    let img = image::DynamicImage::ImageRgba8(
        image::RgbaImage::from_raw(w, h, rgba)
            .ok_or_else(|| Error::Internal("preview buffer allocation".into()))?,
    );
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
        .map_err(|e| Error::Image(e.to_string()))?;
    Ok(out)
}

/// Draw the content into the canvas (no dithering).
pub fn draw_content(
    canvas: &mut Canvas,
    content: &Content,
    spec: &LabelSpec,
    options: &RasterOptions,
) -> Result<()> {
    let margin = dots(options.margin_mm, spec.dpmm)
        .min(canvas.width / 2)
        .min(canvas.height / 2);
    let box_w = canvas.width.saturating_sub(margin * 2);
    let box_h = canvas.height.saturating_sub(margin * 2);
    if box_w == 0 || box_h == 0 {
        return Err(Error::InvalidInput(
            "content box is empty after margins".into(),
        ));
    }
    let content_box = (margin, margin, box_w, box_h);

    match content {
        Content::Text(c) => {
            let font = text::Font::load(&c.family, c.bold)?;
            let size = dots(c.size_mm.max(1.0), spec.dpmm) as f32;
            font.draw_text(canvas, &c.text, size, content_box, c.uppercase);
            Ok(())
        }
        Content::Empty => Ok(()),
        Content::Image(c) => draw_image(canvas, c, content_box),
        Content::Qr(c) => {
            if c.data.is_empty() {
                return Err(Error::InvalidInput("qr data is empty".into()));
            }
            qr::draw(
                canvas,
                &c.data,
                content_box,
                spec.dpmm,
                c.margin_mm,
                c.size_mm,
                c.error_level,
            )
        }
        Content::Barcode(c) => {
            if c.data.is_empty() {
                return Err(Error::InvalidInput("barcode data is empty".into()));
            }
            barcode::draw(
                canvas,
                &c.data,
                c.kind,
                c.module_mm,
                c.height_mm,
                content_box,
                spec.dpmm,
            )
        }
    }
}

fn draw_image(
    canvas: &mut Canvas,
    content: &ImageContent,
    box_: (u32, u32, u32, u32),
) -> Result<()> {
    let img = image::load_from_memory(&content.data)
        .map_err(|e| Error::Image(e.to_string()))?
        .to_luma8();
    let (ix, iy) = (img.width(), img.height());
    let (bx, by, bw, bh) = box_;
    if ix == 0 || iy == 0 {
        return Err(Error::InvalidInput("image has zero dimension".into()));
    }
    // Fit into the box preserving aspect ratio.
    let scale = (bw as f32 / ix as f32).min(bh as f32 / iy as f32);
    let (w, h) = (
        (ix as f32 * scale).round() as u32,
        (iy as f32 * scale).round() as u32,
    );
    let resized = if content.fit == FitMode::Stretch {
        image::imageops::resize(&img, bw, bh, image::imageops::FilterType::Triangle)
    } else {
        image::imageops::resize(
            &img,
            w.max(1),
            h.max(1),
            image::imageops::FilterType::Triangle,
        )
    };
    let (rw, rh) = (resized.width(), resized.height());
    let ox = bx + (bw - rw) / 2;
    let oy = by + (bh - rh) / 2;
    for y in 0..rh {
        for x in 0..rw {
            let v = resized.get_pixel(x, y).0[0];
            let cov = (255.0 - v as f32) / 255.0;
            if v < 255 {
                canvas.darken(ox + x, oy + y, cov);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_png_produces_valid_png() {
        let spec = LabelSpec {
            width_mm: 50.0,
            height_mm: 30.0,
            direction: PrintDirection::Left,
            dpmm: 8.0,
        };
        let content = Content::Text(TextContent {
            text: "Hello NIIMBOT".into(),
            ..Default::default()
        });
        let png = preview_png(&content, &spec).unwrap();
        assert!(png.len() > 8, "png looks empty");
        assert_eq!(&png[..4], &[0x89, b'P', b'N', b'G']);
        // Text must actually darken pixels — a blank label means the
        // font/draw path silently produced nothing. Also assert the ink is
        // roughly centered: glyphs piled up in a corner indicate a broken
        // coordinate mapping (all glyphs at x≈0).
        let img = image::load_from_memory(&png).unwrap().to_luma8();
        let mut min_x = u32::MAX;
        let mut max_x = 0;
        let mut min_y = u32::MAX;
        let mut max_y = 0;
        for (x, y, p) in img.enumerate_pixels() {
            if p.0[0] < 128 {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            }
        }
        assert!(
            max_x - min_x > 50 && max_y - min_y > 5,
            "expected visible text, ink covers x[{min_x}..{max_x}] y[{min_y}..{max_y}]"
        );
        let center_x = (min_x + max_x) as f32 / 2.0;
        let center_y = (min_y + max_y) as f32 / 2.0;
        assert!(
            (center_x - 200.0).abs() <= 15.0 && (center_y - 120.0).abs() <= 15.0,
            "text should be centered, ink center = ({center_x}, {center_y})"
        );
    }
}
