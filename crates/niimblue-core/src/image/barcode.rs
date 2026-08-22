//! 1D barcode rendering (barcoders crate).

use crate::error::{Error, Result};
use crate::image::Canvas;

use super::BarcodeKind;

/// Encode Code128 data.
///
/// barcoders 2.0 requires the charset start marker ('À' A, 'Ɓ' B, 'Ć' C);
/// labels for printers contain plain ASCII, so the default charset B is
/// prepended when the caller did not pick one.
fn code128_encode(data: &str) -> Result<Vec<u8>> {
    let text = if data.starts_with(['À', 'Ɓ', 'Ć']) {
        data.to_string()
    } else {
        format!("Ɓ{data}")
    };
    barcoders::sym::code128::Code128::new(text)
        .map(|c| c.encode())
        .map_err(|e| Error::InvalidInput(format!("barcode data invalid: {e}")))
}

/// Draw a barcode centered inside the content box.
///
/// barcoders 2.0 encoders emit a flat bit vector (one byte per module, 0/1);
/// each module is painted `module` dots wide and `bar_h` tall.
pub fn draw(
    canvas: &mut Canvas,
    data: &str,
    kind: BarcodeKind,
    module_mm: f32,
    height_mm: Option<f32>,
    box_: (u32, u32, u32, u32),
    dpmm: f32,
) -> Result<()> {
    let (bx, by, bw, bh) = box_;
    let module = (module_mm * dpmm).round().max(1.0) as u32;

    let bits: Vec<u8> = match kind {
        BarcodeKind::Code128 => code128_encode(data)?,
        BarcodeKind::Code39 => barcoders::sym::code39::Code39::new(data)
            .map_err(|e| Error::InvalidInput(format!("barcode data invalid: {e}")))?
            .encode(),
        BarcodeKind::Ean13 => {
            if !data.chars().all(|c| c.is_ascii_digit()) {
                return Err(Error::InvalidInput("EAN-13 requires digits only".into()));
            }
            barcoders::sym::ean13::EAN13::new(data)
                .map_err(|e| Error::InvalidInput(format!("barcode data invalid: {e}")))?
                .encode()
        }
    };
    let n_cols = bits.len();
    if n_cols == 0 {
        return Err(Error::InvalidInput("barcode produced empty pattern".into()));
    }
    let bar_w = (n_cols as u32) * module;
    let bar_h = height_mm
        .map(|mm| ((mm * dpmm).round() as u32).max(module))
        .unwrap_or_else(|| (bh as f32 * 0.6) as u32);
    let ox = bx + bw.saturating_sub(bar_w) / 2;
    let oy = by + bh.saturating_sub(bar_h) / 2;
    let bar_bottom = (oy + bar_h).min(by + bh);

    for (idx, &bit) in bits.iter().enumerate() {
        if bit == 0 {
            continue;
        }
        let sx = ox + (idx as u32) * module;
        for dy in oy..bar_bottom {
            for dx in sx..sx + module {
                canvas.darken(dx, dy, 1.0);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code128_draws_bars() {
        let mut canvas = Canvas::new(200, 40);
        draw(
            &mut canvas,
            "NIIMBOT-TEST",
            BarcodeKind::Code128,
            0.25,
            None,
            (4, 4, 192, 32),
            8.0,
        )
        .unwrap();
        let ink: usize = canvas.data.iter().filter(|v| **v < 255).count();
        let ink_cols = ink;
        assert!(ink_cols > 100, "expected bars, got {ink_cols}");
    }

    #[test]
    fn ean13_rejects_wrong_length() {
        let mut canvas = Canvas::new(200, 40);
        assert!(
            draw(
                &mut canvas,
                "123",
                BarcodeKind::Ean13,
                0.25,
                None,
                (0, 0, 200, 40),
                8.0
            )
            .is_err()
        );
    }
}
