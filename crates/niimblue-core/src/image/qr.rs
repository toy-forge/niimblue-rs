//! QR code rendering (qrcode crate, equivalent of `textToQrCode`).

use crate::error::{Error, Result};
use crate::image::Canvas;

use super::QrErrorLevel;

/// Draw a QR code centered inside the content box.
///
/// `size_mm` overrides the code side length; when `None` the code is scaled
/// to fit the box (minus the quiet zone).
pub fn draw(
    canvas: &mut Canvas,
    data: &str,
    box_: (u32, u32, u32, u32),
    dpmm: f32,
    margin_mm: f32,
    size_mm: Option<f32>,
    error_level: QrErrorLevel,
) -> Result<()> {
    let level = match error_level {
        QrErrorLevel::L => qrcode::EcLevel::L,
        QrErrorLevel::M => qrcode::EcLevel::M,
        QrErrorLevel::Q => qrcode::EcLevel::Q,
        QrErrorLevel::H => qrcode::EcLevel::H,
    };
    let code = qrcode::QrCode::with_error_correction_level(data, level)
        .map_err(|e| Error::Font(e.to_string()))?;
    let base_size = code.width();
    let modules = code.into_colors();

    let (bx, by, bw, bh) = box_;
    let quiet = (margin_mm * dpmm) as u32;
    let inner = size_mm
        .map(|mm| ((mm * dpmm).round().max(1.0) as u32).saturating_sub(quiet * 2))
        .unwrap_or_else(|| bw.min(bh).saturating_sub(quiet * 2));
    let module_res = (inner / base_size as u32).max(1);

    let side = (base_size as u32) * module_res + quiet * 2;
    let ox = bx + bw.saturating_sub(side) / 2;
    let oy = by + bh.saturating_sub(side) / 2;

    for y in 0..base_size {
        for x in 0..base_size {
            let dark = matches!(modules.get(y * base_size + x), Some(qrcode::Color::Dark));
            if dark {
                let sx = ox + quiet + (x as u32) * module_res;
                let sy = oy + quiet + (y as u32) * module_res;
                for dy in sy..sy + module_res {
                    for dx in sx..sx + module_res {
                        canvas.darken(dx, dy, 1.0);
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_draws_solid_modules() {
        let mut canvas = Canvas::new(120, 120);
        draw(
            &mut canvas,
            "https://example.com",
            (0, 0, 120, 120),
            4.0,
            2.0,
            None,
            QrErrorLevel::M,
        )
        .unwrap();
        let ink = canvas.data.iter().filter(|v| **v < 255).count();
        assert!(ink > 50, "expected solid QR area, got {ink}");
    }
}
