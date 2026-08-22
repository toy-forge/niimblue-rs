//! Label rasterization — the dot-level encoding the printer expects.
//!
//! Ports the reference `encodeCanvas`: a binary bitmap (one byte per pixel,
//! nonzero = ink) is turned into per-row `RowPart`s (empty / pixels / check)
//! with consecutive identical rows merged through `repeat`. Rows are 1 bit per
//! pixel, MSB first, 8 pixels per byte.

use crate::error::{Error, Result};
use crate::model::PrintDirection;

/// Fully encoded label data, ready for the print task layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedImage {
    /// Columns (dots); must not exceed the print head pixels.
    pub cols: u16,
    /// Rows (dots) = print length in dots.
    pub rows: u16,
    pub parts: Vec<RowPart>,
}

/// One part of the encoded rows; equivalent of the reference `rowsData` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowPart {
    /// Blank row run.
    Void { row: u16, repeat: u16 },
    /// Row with black pixels (1 bit per pixel, MSB first).
    Pixels {
        row: u16,
        repeat: u16,
        data: Vec<u8>,
        black: u16,
    },
    /// Check line marker (black-line sensor calibration).
    Check(u16),
}

/// Which check-line strategy applies (reference: `ENCODE_MODE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckMode {
    /// Only for B21 family tasks (row-based; see `raster::CHECK_INTERVAL`).
    Row,
    /// No check lines (B1 family only supports page-based checks, which the
    /// task driver does not emit yet).
    None,
}

const CHECK_INTERVAL: u16 = 200;

/// Encode a binary bitmap (rows of `src_w` pixels, nonzero = ink) into
/// [`EncodedImage`].
///
/// `direction` matches the reference `canvasToRow`:
/// - `Top` keeps the bitmap as is (cols = width, rows = height).
/// - `Left` rotates 90° so the print head sweeps the long side (cols = height,
///   rows = width), rows are bit-reversed across columns.
pub fn encode(
    bitmap: &[u8],
    src_w: usize,
    src_h: usize,
    direction: PrintDirection,
    check: CheckMode,
) -> Result<EncodedImage> {
    // The bitmap is one byte per pixel (canvas layout); `src_row_bytes` is
    // only the packed size, so accept exactly the pixel count.
    if bitmap.len() < src_w * src_h {
        return Err(Error::InvalidInput(format!(
            "bitmap too small: {} bytes for {}x{}",
            bitmap.len(),
            src_w,
            src_h
        )));
    }
    let (cols, rows) = match direction {
        PrintDirection::Top => (src_w as u16, src_h as u16),
        PrintDirection::Left => (src_h as u16, src_w as u16),
    };
    let row_bytes = (cols as usize).div_ceil(8);

    let mut parts: Vec<RowPart> = Vec::new();
    let mut run: Option<(RowPartKind, u16, u16, Vec<u8>, u16)> = None; // (kind, start_row, count, data, black)

    for row in 0..rows {
        // Build the raw row data (zero-padded to a full byte).
        let mut data = vec![0u8; row_bytes];
        let mut black: u16 = 0;
        for x in 0..cols as usize {
            let (sx, sy) = match direction {
                PrintDirection::Top => (x, row as usize),
                // Transpose: out(x, row) = in(src_h - 1 - x, row).
                PrintDirection::Left => (row as usize, src_h - 1 - x),
            };
            let ink = bitmap[sy * src_w + sx] != 0;
            if ink {
                data[x / 8] |= 0x80 >> (x % 8);
                black += 1;
            }
        }
        let is_check = check == CheckMode::Row && row % CHECK_INTERVAL == CHECK_INTERVAL - 1;
        let kind = if is_check {
            RowPartKind::Check
        } else if black == 0 {
            RowPartKind::Void
        } else {
            RowPartKind::Pixels
        };

        match run.take() {
            None => {
                run = Some((kind, row, 1, data, black));
            }
            Some((prev_kind, start, count, prev_data, prev_black)) => {
                let same = prev_kind == kind
                    && kind != RowPartKind::Check
                    && prev_black == black
                    && prev_data == data;
                // The wire format holds the repeat count in one byte; a run
                // longer than 255 rows is emitted as two consecutive parts.
                if same && count < 255 {
                    run = Some((kind, start, count + 1, prev_data, prev_black));
                } else {
                    push_part(&mut parts, prev_kind, start, count, prev_data, prev_black);
                    run = Some((kind, row, 1, data, black));
                }
            }
        }
    }
    if let Some((kind, start, count, data, black)) = run {
        push_part(&mut parts, kind, start, count, data, black);
    }

    Ok(EncodedImage { cols, rows, parts })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowPartKind {
    Void,
    Pixels,
    Check,
}

fn push_part(
    parts: &mut Vec<RowPart>,
    kind: RowPartKind,
    start: u16,
    count: u16,
    data: Vec<u8>,
    black: u16,
) {
    match kind {
        RowPartKind::Void => parts.push(RowPart::Void {
            row: start,
            repeat: count,
        }),
        RowPartKind::Pixels => parts.push(RowPart::Pixels {
            row: start,
            repeat: count,
            data,
            black,
        }),
        RowPartKind::Check => {
            for i in 0..count {
                parts.push(RowPart::Check(start + i));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_white_becomes_void_run() {
        // One byte per pixel: 32 cols x 3 rows.
        let bmp = vec![0u8; 32 * 3];
        let enc = encode(&bmp, 32, 3, PrintDirection::Top, CheckMode::None).unwrap();
        assert_eq!(enc.cols, 32);
        assert_eq!(enc.rows, 3);
        assert_eq!(enc.parts, vec![RowPart::Void { row: 0, repeat: 3 }]);
    }

    #[test]
    fn single_ink_pixel_packs_msb_first() {
        let mut bmp = vec![0u8; 32 * 2];
        bmp[0] = 1; // pixel (0, 0) → bit 7 of byte 0
        bmp[8] = 1; // pixel (8, 0) → bit 7 of byte 1
        let enc = encode(&bmp, 32, 2, PrintDirection::Top, CheckMode::None).unwrap();
        assert_eq!(enc.parts.len(), 2);
        assert_eq!(
            enc.parts[0],
            RowPart::Pixels {
                row: 0,
                repeat: 1,
                data: vec![0x80, 0x80, 0x00, 0x00],
                black: 2,
            }
        );
        assert_eq!(enc.parts[1], RowPart::Void { row: 1, repeat: 1 });
    }

    #[test]
    fn left_direction_rotates() {
        // 4x2 bitmap: pixel at (x=3, y=0) is set.
        let mut bmp = vec![0u8; 8];
        bmp[3] = 1;
        let enc = encode(&bmp, 4, 2, PrintDirection::Left, CheckMode::None).unwrap();
        // cols = src_h = 2, rows = src_w = 4; row_bytes = 1
        assert_eq!((enc.cols, enc.rows), (2, 4));
        // Left: out(x, row) = in(src_h - 1 - x, row).
        // Pixel in(3, 0) → output row 3, x = 1 → bit 6 (0x40) of row 3.
        assert_eq!(
            enc.parts,
            vec![
                RowPart::Void { row: 0, repeat: 3 },
                RowPart::Pixels {
                    row: 3,
                    repeat: 1,
                    data: vec![0x40],
                    black: 1,
                },
            ]
        );
    }

    #[test]
    fn check_rows_are_emitted_every_200() {
        let bmp = vec![0u8; 8 * 205];
        let enc = encode(&bmp, 8, 205, PrintDirection::Top, CheckMode::Row).unwrap();
        assert_eq!(
            enc.parts,
            vec![
                RowPart::Void {
                    row: 0,
                    repeat: 199
                },
                RowPart::Check(199),
                RowPart::Void {
                    row: 200,
                    repeat: 5
                },
            ]
        );
    }
}
