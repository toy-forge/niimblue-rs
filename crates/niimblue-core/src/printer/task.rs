//! Print task variants.
//!
//! Different NIIMBOT firmware generations use different command layouts for a
//! print job (page size byte count, print start variant, quantity handling).
//! This module knows those differences as *data*; the async driver lives in
//! [`super::core`].

use crate::error::{Error, Result};
use crate::image::raster::EncodedImage;

use super::packet::{be, req};

/// Print task variant (reference: `print_tasks` in the web implementation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintTaskKind {
    /// Old D11 protocol (1-byte page size, page-index finish).
    D11V1,
    /// D110 / B21S class (4-byte page size, status poll).
    D110,
    /// B1 (7-byte print start, 6-byte page size).
    B1,
    /// B21 (4-byte page size, print-end poll finish).
    B21V1,
    /// B21 L2B (B21V1 with retries and page-end poll finish).
    B21L2B,
    /// D110M v4 / B1_PRO class (9-byte print start, 13-byte page size).
    D110MV4,
    /// H1S (2-byte print start, 9-byte page size).
    H1S,
}

/// A single protocol packet to send (command id + payload).
pub type Packet = (u8, Vec<u8>);

/// Build a payload with a 2-byte big-endian row prefix followed by `rest`.
fn row_payload(row: u16, rest: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + rest.len());
    out.extend_from_slice(&be::u16(row));
    out.extend_from_slice(rest);
    out
}

pub fn set_density_packet(density: u8) -> Packet {
    (req::SET_DENSITY, vec![density])
}

pub fn set_label_type_packet(label_type: u8) -> Packet {
    (req::SET_LABEL_TYPE, vec![label_type])
}

/// Packets sent before the actual page data (mirrors `printInit`).
pub fn init_packets(
    task: PrintTaskKind,
    total_pages: u16,
    color: u8,
    speed: u8,
    density: u8,
    label_type: u8,
) -> Vec<Packet> {
    let mut packets = vec![
        set_density_packet(density),
        set_label_type_packet(label_type),
    ];
    let start = match task {
        PrintTaskKind::D11V1
        | PrintTaskKind::D110
        | PrintTaskKind::B21V1
        | PrintTaskKind::B21L2B => (req::PRINT_START, vec![0x01]),
        PrintTaskKind::H1S => (req::PRINT_START, be::u16(total_pages).to_vec()),
        PrintTaskKind::B1 => {
            let mut payload = vec![0u8; 7];
            payload[..2].copy_from_slice(&be::u16(total_pages));
            payload[6] = color;
            (req::PRINT_START, payload)
        }
        PrintTaskKind::D110MV4 => {
            let mut payload = vec![0u8; 9];
            payload[..2].copy_from_slice(&be::u16(total_pages));
            payload[6] = color;
            payload[7] = speed;
            (req::PRINT_START, payload)
        }
    };
    packets.push(start);
    packets
}

/// A planned per-page packet sequence plus driver hints.
pub struct PagePlan {
    /// One-way PrintStatus before the page packets (D110M_V4 quirk).
    pub one_way_status: bool,
    /// PageStart is retried until it answers 1 (B21_L2B quirk).
    pub retry_page_start: bool,
    /// Loop per copy: B21-family tasks have no quantity field on the wire, so
    /// the driver must send the whole page sequence once per copy. Other
    /// tasks encode quantity in the page size packet and run once.
    pub loop_per_copy: bool,
    pub packets: Vec<Packet>,
}

/// Build the page packet sequence for the given task, image and copy count.
pub fn page_plan(
    task: PrintTaskKind,
    image: &EncodedImage,
    quantity: u16,
    printhead_pixels: u16,
) -> Result<PagePlan> {
    if image.cols > printhead_pixels {
        return Err(Error::InvalidInput(format!(
            "label width ({} dots) exceeds the print head ({} dots)",
            image.cols, printhead_pixels
        )));
    }

    let (rows, cols) = (image.rows, image.cols);
    let page_size = match task {
        PrintTaskKind::D11V1 => (req::SET_PAGE_SIZE, be::u16(rows).to_vec()),
        PrintTaskKind::D110 | PrintTaskKind::B21V1 | PrintTaskKind::B21L2B => {
            (req::SET_PAGE_SIZE, [be::u16(rows), be::u16(cols)].concat())
        }
        PrintTaskKind::B1 => (
            req::SET_PAGE_SIZE,
            [be::u16(rows), be::u16(cols), be::u16(quantity)].concat(),
        ),
        PrintTaskKind::H1S => {
            let mut payload = Vec::with_capacity(9);
            payload.extend_from_slice(&be::u16(rows));
            payload.extend_from_slice(&be::u16(cols));
            payload.extend_from_slice(&be::u16(quantity));
            payload.extend_from_slice(&be::u16(0)); // cut height
            payload.push(0); // cut type
            (req::SET_PAGE_SIZE, payload)
        }
        PrintTaskKind::D110MV4 => {
            let mut payload = Vec::with_capacity(13);
            payload.extend_from_slice(&be::u16(rows));
            payload.extend_from_slice(&be::u16(cols));
            payload.extend_from_slice(&be::u16(quantity));
            payload.extend_from_slice(&be::u16(0)); // cut height
            payload.push(0); // cut type
            payload.push(0x00); // unknown
            payload.push(0); // send all
            payload.extend_from_slice(&be::u16(0)); // part height
            (req::SET_PAGE_SIZE, payload)
        }
    };

    let mut packets = if task == PrintTaskKind::D11V1 || task == PrintTaskKind::D110 {
        // Old tasks explicit clean + quantity packets.
        vec![(req::PRINT_CLEAR, vec![0x01])]
    } else {
        Vec::new()
    };

    packets.push(page_size);
    if task == PrintTaskKind::D11V1 || task == PrintTaskKind::D110 {
        packets.push((req::PRINT_QUANTITY, be::u16(quantity).to_vec()));
    }
    packets.extend(image_packets(task, image, printhead_pixels));
    packets.push((req::PAGE_END, vec![0x01]));

    Ok(PagePlan {
        one_way_status: task == PrintTaskKind::D110MV4,
        retry_page_start: task == PrintTaskKind::B21L2B,
        loop_per_copy: matches!(task, PrintTaskKind::B21V1 | PrintTaskKind::B21L2B),
        packets,
    })
}

/// Convert encoded rows into bitmap row packets (mirrors `writeImageData`).
pub fn image_packets(
    task: PrintTaskKind,
    image: &EncodedImage,
    printhead_pixels: u16,
) -> Vec<Packet> {
    let counts_mode = match task {
        PrintTaskKind::B21V1 | PrintTaskKind::B21L2B => CountsMode::Total,
        _ => CountsMode::Auto,
    };
    let check_line = matches!(task, PrintTaskKind::B21V1 | PrintTaskKind::B21L2B);
    let mut out = Vec::new();
    for part in &image.parts {
        // The repeat count occupies a single protocol byte, so the rasterizer
        // caps runs at 255 rows and only values ≤ 255 reach this point.
        match part {
            crate::image::raster::RowPart::Void { row, repeat } => {
                out.push((req::PRINT_EMPTY_ROW, row_payload(*row, &[*repeat as u8])));
            }
            crate::image::raster::RowPart::Pixels {
                row,
                repeat,
                data,
                black,
            } => {
                let counts = count_black(data, printhead_pixels, counts_mode);
                if *black <= 6 {
                    let indexes = index_pixels(data);
                    let mut payload =
                        row_payload(*row, &[counts[0], counts[1], counts[2], *repeat as u8]);
                    payload.extend(indexes);
                    out.push((req::PRINT_BITMAP_ROW_INDEXED, payload));
                } else {
                    let mut payload =
                        row_payload(*row, &[counts[0], counts[1], counts[2], *repeat as u8]);
                    payload.extend_from_slice(data);
                    out.push((req::PRINT_BITMAP_ROW, payload));
                }
            }
            crate::image::raster::RowPart::Check(row) => {
                if check_line {
                    out.push((req::PRINTER_CHECK_LINE, row_payload(*row, &[0x01])));
                }
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CountsMode {
    Auto,
    Total,
}

/// Compute the 3-byte black pixel count field.
///
/// - `Total`: `[0, lo, hi]` of the number of black pixels.
/// - `Split`: one byte per printhead third (chunk size = head/8/3), so rows
///   wider than 3 chunks fall back to total.
fn count_black(data: &[u8], printhead_pixels: u16, mode: CountsMode) -> [u8; 3] {
    let total: u32 = data.iter().map(|b| b.count_ones()).sum();
    let chunk = (printhead_pixels / 8 / 3) as usize;
    let fits_split = chunk > 0 && data.len() <= chunk * 3;
    let split = mode == CountsMode::Auto && fits_split;
    if split {
        let mut parts = [0u8; 3];
        for (byte_n, value) in data.iter().enumerate() {
            let idx = (byte_n / chunk).min(2);
            let fill = parts[idx].saturating_add(value.count_ones() as u8);
            parts[idx] = fill;
        }
        parts
    } else {
        [0, (total & 0xff) as u8, ((total >> 8) & 0xff) as u8]
    }
}

/// Enumerate set pixels as 16-bit big-endian indexes (used by the indexed
/// bitmap row packet; printers power off above 6 black pixels per row).
fn index_pixels(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for (byte_pos, value) in data.iter().enumerate() {
        for bit in 0..8 {
            if value & (1 << (7 - bit)) != 0 {
                let idx = (byte_pos * 8 + bit) as u16;
                out.extend_from_slice(&be::u16(idx));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::raster::RowPart;

    fn image_with_row(data: Vec<u8>, black: u16) -> EncodedImage {
        EncodedImage {
            cols: (data.len() * 8) as u16,
            rows: 1,
            parts: vec![RowPart::Pixels {
                row: 0,
                repeat: 1,
                data,
                black,
            }],
        }
    }

    #[test]
    fn total_counts_are_little_endian_in_bytes_1_and_2() {
        // 19 black pixels → [0, 19, 0]
        let data = vec![0xff, 0x00, 0xdf, 0x0f];
        let counts = count_black(&data, 384, CountsMode::Total);
        assert_eq!(counts, [0, 19, 0]);
    }

    #[test]
    fn split_counts_use_printhead_chunks() {
        // head 96 → chunk 4 bytes; 12-byte row fits → one byte per chunk.
        let mut data = vec![0x00u8; 12];
        data[0] = 0xff; // 8 black in chunk 0
        data[8] = 0x01; // 1 black in chunk 2
        let counts = count_black(&data, 96, CountsMode::Auto);
        assert_eq!(counts, [8, 0, 1]);
    }

    #[test]
    fn auto_falls_back_to_total_for_wide_rows() {
        let data = vec![0xaau8; 400]; // too wide for split with head 96
        let counts = count_black(&data, 96, CountsMode::Auto);
        let total: u32 = data.iter().map(|b| b.count_ones()).sum();
        assert_eq!(
            counts,
            [0, (total & 0xff) as u8, ((total >> 8) & 0xff) as u8]
        );
    }

    #[test]
    fn indexed_row_packet_for_sparse_row() {
        // 2 black pixels at positions 0 and 9 → indexes 0x0000, 0x0009.
        let data = vec![0x80u8, 0x40];
        let packets = image_packets(PrintTaskKind::D110, &image_with_row(data, 2), 96);
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].0, req::PRINT_BITMAP_ROW_INDEXED);
        // row(2,BE) + counts(3) + repeat(1) + 2*2(indexes) = 10 bytes payload.
        assert_eq!(packets[0].1.len(), 10);
        // Both pixels are in printhead chunk 0 (chunk = 96/8/3 = 4 bytes).
        assert_eq!(&packets[0].1[..3], &[0x00, 0x00, 0x02]);
        assert_eq!(&packets[0].1[6..10], &[0x00, 0x00, 0x00, 0x09]);
    }

    #[test]
    fn dense_row_uses_bitmap_row_packet() {
        let data = vec![0xffu8; 3];
        let packets = image_packets(PrintTaskKind::D110, &image_with_row(data.clone(), 24), 96);
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].0, req::PRINT_BITMAP_ROW);
        // 24 black dots in chunk 0 of a 96-dot printhead → [24, 0, 0].
        let mut expected = vec![0x00, 0x00, 0x18, 0x00, 0x00, 0x01];
        expected.extend_from_slice(&data);
        assert_eq!(packets[0].1, expected);
    }
}
