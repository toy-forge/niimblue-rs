//! NIIMBOT binary protocol packet codec.
//!
//! Frames look like: `55 55 CMD LEN PAYLOAD(0..=255) XOR AA AA`, where the
//! checksum is the xor of CMD, LEN and every payload byte. The `Connect`
//! command is special and is prefixed with a `0x03` byte on the wire.
//!
//! References: the public NIIMBOT interfacing documentation and the wire
//! format used by the reference web implementation.

// The command/response tables below document the full protocol. Individual
// entries are used depending on device family; a driver that only wires a
// subset would otherwise constantly trip the dead-code lint against the
// reference tables, so treat this module as specification data.
#![allow(dead_code)]

/// Command ID constants (requests, client → printer).
pub mod req {
    pub const PRINT_START: u8 = 0x01;
    pub const PAGE_START: u8 = 0x03;
    pub const ANTIFAKE: u8 = 0x0b;
    pub const GET_PRINT_QUALITY: u8 = 0x0d;
    pub const GET_CURRENT_TIME_FORMAT: u8 = 0x12;
    pub const SET_PAGE_SIZE: u8 = 0x13;
    pub const PRINT_QUANTITY: u8 = 0x15;
    pub const RFID_INFO: u8 = 0x1a;
    pub const RFID_INFO_2: u8 = 0x1c;
    pub const PRINT_CLEAR: u8 = 0x20;
    pub const SET_DENSITY: u8 = 0x21;
    pub const SET_LABEL_TYPE: u8 = 0x23;
    pub const SET_AUTO_SHUTDOWN_TIME: u8 = 0x27;
    pub const PRINTER_RESET: u8 = 0x28;
    pub const PRINTER_INFO: u8 = 0x40;
    pub const RFID_SUCCESS_TIMES: u8 = 0x54;
    pub const SOUND_SETTINGS: u8 = 0x58;
    pub const CALIBRATE_HEIGHT: u8 = 0x59;
    pub const PRINT_TEST_PAGE: u8 = 0x5a;
    pub const WRITE_RFID: u8 = 0x70;
    pub const PRINT_BITMAP_ROW_INDEXED: u8 = 0x83;
    pub const PRINT_EMPTY_ROW: u8 = 0x84;
    pub const PRINT_BITMAP_ROW: u8 = 0x85;
    pub const PRINTER_CHECK_LINE: u8 = 0x86;
    pub const PRINT_STATUS: u8 = 0xa3;
    pub const PRINTER_STATUS_DATA: u8 = 0xa5;
    pub const PRINTER_CONFIG: u8 = 0xaf;
    pub const CONNECT: u8 = 0xc1;
    pub const CANCEL_PRINT: u8 = 0xda;
    pub const HEARTBEAT: u8 = 0xdc;
    pub const PAGE_END: u8 = 0xe3;
    pub const PRINT_END: u8 = 0xf3;
}

/// Command ID constants (responses, printer → client).
pub mod resp {
    pub const IN_PRINT_START: u8 = 0x02;
    pub const IN_PAGE_START: u8 = 0x04;
    pub const IN_ANTIFAKE: u8 = 0x0c;
    pub const IN_GET_PRINT_QUALITY: u8 = 0x0d;
    pub const IN_GET_CURRENT_TIME_FORMAT: u8 = 0x12;
    pub const IN_SET_PAGE_SIZE: u8 = 0x14;
    pub const IN_PRINT_QUANTITY: u8 = 0x16;
    pub const IN_RFID_INFO: u8 = 0x1b;
    pub const IN_RFID_INFO_2: u8 = 0x1d;
    pub const IN_PRINT_CLEAR: u8 = 0x30;
    pub const IN_SET_DENSITY: u8 = 0x31;
    pub const IN_SET_LABEL_TYPE: u8 = 0x33;
    pub const IN_SET_AUTO_SHUTDOWN_TIME: u8 = 0x37;
    pub const IN_PRINTER_RESET: u8 = 0x38;
    pub const IN_LABEL_POSITIONING_CALIBRATION: u8 = 0x8f;
    pub const IN_PRINTER_INFO_DENSITY: u8 = 0x41;
    pub const IN_PRINTER_INFO_SPEED: u8 = 0x42;
    pub const IN_PRINTER_INFO_LABEL_TYPE: u8 = 0x43;
    pub const IN_PRINTER_INFO_LANGUAGE: u8 = 0x46;
    pub const IN_PRINTER_INFO_AUTO_SHUTDOWN_TIME: u8 = 0x47;
    pub const IN_PRINTER_INFO_MODEL_ID: u8 = 0x48;
    pub const IN_PRINTER_INFO_SOFTWARE_VERSION: u8 = 0x49;
    pub const IN_PRINTER_INFO_CHARGE_LEVEL: u8 = 0x4a;
    pub const IN_PRINTER_INFO_SERIAL_NUMBER: u8 = 0x4b;
    pub const IN_PRINTER_INFO_HARDWARE_VERSION: u8 = 0x4c;
    pub const IN_PRINTER_INFO_BLUETOOTH_ADDRESS: u8 = 0x4d;
    pub const IN_PRINTER_INFO_PRINT_MODE: u8 = 0x4e;
    pub const IN_PRINTER_INFO_AREA: u8 = 0x4f;
    pub const IN_RFID_SUCCESS_TIMES: u8 = 0x64;
    pub const IN_SOUND_SETTINGS: u8 = 0x68;
    pub const IN_CALIBRATE_HEIGHT: u8 = 0x69;
    pub const IN_PRINT_TEST_PAGE: u8 = 0x6a;
    pub const IN_WRITE_RFID: u8 = 0x71;
    pub const IN_PRINTER_CHECK_LINE: u8 = 0xd3;
    pub const IN_PRINT_STATUS: u8 = 0xb3;
    pub const IN_PRINTER_STATUS_DATA: u8 = 0xb5;
    pub const IN_PRINTER_CONFIG: u8 = 0xbf;
    pub const IN_CONNECT: u8 = 0xc2;
    pub const IN_CANCEL_PRINT: u8 = 0xd0;
    pub const IN_HEARTBEAT_ADVANCED1: u8 = 0xdd;
    pub const IN_HEARTBEAT_BASIC: u8 = 0xde;
    pub const IN_HEARTBEAT_UNKNOWN: u8 = 0xdf;
    pub const IN_HEARTBEAT_ADVANCED2: u8 = 0xd9;
    pub const IN_PAGE_END: u8 = 0xe4;
    pub const IN_PRINT_END: u8 = 0xf4;
    pub const IN_PRINTER_PAGE_INDEX: u8 = 0xe0;
    pub const IN_PRINT_ERROR: u8 = 0xdb;
}

/// PrinterInfo sub-queries (request payload of [`req::PRINTER_INFO`]).
pub mod info_type {
    pub const DENSITY: u8 = 1;
    pub const SPEED: u8 = 2;
    pub const LABEL_TYPE: u8 = 3;
    pub const LANGUAGE: u8 = 6;
    pub const AUTO_SHUTDOWN_TIME: u8 = 7;
    pub const MODEL_ID: u8 = 8;
    pub const SOFTWARE_VERSION: u8 = 9;
    pub const BATTERY_CHARGE_LEVEL: u8 = 10;
    pub const SERIAL_NUMBER: u8 = 11;
    pub const HARDWARE_VERSION: u8 = 12;
    pub const BLUETOOTH_ADDRESS: u8 = 13;
    pub const PRINT_MODE: u8 = 14;
    pub const AREA: u8 = 15;
}

/// Heartbeat sub-queries (request payload of [`req::HEARTBEAT`]).
pub mod heartbeat_type {
    pub const ADVANCED1: u8 = 1;
    pub const BASIC: u8 = 2;
    pub const UNKNOWN: u8 = 3;
    pub const ADVANCED2: u8 = 4;
}

/// Label type values (request payload of [`req::SET_LABEL_TYPE`]).
pub mod label_type {
    pub const INVALID: u8 = 0;
    /// Default for most label printers (with gaps).
    pub const WITH_GAPS: u8 = 1;
    pub const BLACK: u8 = 2;
    pub const CONTINUOUS: u8 = 3;
    pub const PERFORATED: u8 = 4;
    pub const TRANSPARENT: u8 = 5;
    pub const PVC_TAG: u8 = 6;
    pub const BLACK_MARK_GAP: u8 = 10;
    pub const HEAT_SHRINK_TUBE: u8 = 11;
}

/// Maximum payload length (length byte is one byte).
pub const MAX_PAYLOAD: usize = 255;
/// Minimum frame size on the wire (with zero-length payload).
pub const MIN_FRAME: usize = 7;

pub const HEAD: [u8; 2] = [0x55, 0x55];
pub const TAIL: [u8; 2] = [0xaa, 0xaa];

/// Encode a frame. When `connect` is true the third `0x03` byte is prepended
/// outside the frame (protocol quirk for the Connect command).
pub fn encode(cmd: u8, payload: &[u8], connect: bool) -> crate::error::Result<Vec<u8>> {
    if payload.len() > MAX_PAYLOAD {
        return Err(crate::error::Error::InvalidInput(format!(
            "payload too large: {} > {MAX_PAYLOAD}",
            payload.len()
        )));
    }
    // the connect prefix lives at the beginning of the inner frame itself (no frame)
    let mut buf = Vec::with_capacity(payload.len() + MIN_FRAME + usize::from(connect));
    if connect {
        buf.push(0x03);
    }
    buf.extend_from_slice(&HEAD);
    buf.push(cmd);
    buf.push(payload.len() as u8);
    buf.extend_from_slice(payload);
    let checksum = checksum(cmd, payload);
    buf.push(checksum);
    buf.extend_from_slice(&TAIL);
    Ok(buf)
}

/// XOR checksum computed over cmd, length and payload bytes.
pub fn checksum(cmd: u8, payload: &[u8]) -> u8 {
    let mut acc = cmd ^ (payload.len() as u8);
    for b in payload {
        acc ^= b;
    }
    acc
}

/// A decoded frame: command id + payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub cmd: u8,
    pub payload: Vec<u8>,
}

/// Streaming parser for a raw byte stream. Handles resync when garbage bytes
/// (e.g. leading `0x03` or noise) appear between frames.
#[derive(Debug, Default)]
pub struct FrameParser {
    buf: Vec<u8>,
}

impl FrameParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed raw bytes; returns all complete frames extracted in order.
    pub fn feed(&mut self, chunk: &[u8]) -> Vec<Frame> {
        self.buf.extend_from_slice(chunk);
        self.try_parse()
    }

    fn try_parse(&mut self) -> Vec<Frame> {
        let mut frames = Vec::new();
        loop {
            // Locate the 0x55 0x55 head.
            let mut start = None;
            for i in 0..self.buf.len().saturating_sub(1) {
                if self.buf[i] == HEAD[0] && self.buf[i + 1] == HEAD[1] {
                    start = Some(i);
                    break;
                }
            }
            let Some(start) = start else {
                // Keep at most one byte in reserve for a head split across chunks.
                if self.buf.len() > 1 {
                    self.buf.drain(..self.buf.len() - 1);
                }
                return frames;
            };

            // Garbage before the head.
            if start > 0 {
                self.buf.drain(..start);
                continue;
            }

            // Need at least MIN_FRAME bytes to know the length byte.
            if self.buf.len() < MIN_FRAME {
                return frames;
            }
            let len = self.buf[3] as usize;
            let frame_len = MIN_FRAME + len;
            if self.buf.len() < frame_len {
                if self.buf.len() > 24 {
                    // Impossible framing: drop the leading byte and resync.
                    self.buf.remove(0);
                    continue;
                }
                return frames;
            }
            // Tail check.
            let tail_ok = self.buf[frame_len - 2] == TAIL[0] && self.buf[frame_len - 1] == TAIL[1];
            let payload = &self.buf[4..4 + len];
            let checksum_ok = self.buf[4 + len] == checksum(self.buf[2], payload);

            if !tail_ok || !checksum_ok {
                // Resync one byte at a time.
                self.buf.remove(0);
                continue;
            }

            frames.push(Frame {
                cmd: self.buf[2],
                payload: payload.to_vec(),
            });
            self.buf.drain(..frame_len);
        }
    }
}

/// Expected response command ids for a request command.
///
/// The printer answers most commands with `request+1`; heartbeats and info
/// queries use dedicated families.
pub fn expected_responses(cmd: u8) -> &'static [u8] {
    use resp::*;
    match cmd {
        req::PRINT_START => &[IN_PRINT_START],
        req::PAGE_START => &[IN_PAGE_START],
        req::PAGE_END => &[IN_PAGE_END],
        req::PRINT_END => &[IN_PRINT_END],
        req::PRINT_CLEAR => &[IN_PRINT_CLEAR],
        req::PRINT_QUANTITY => &[IN_PRINT_QUANTITY],
        req::PRINT_STATUS => &[IN_PRINT_STATUS],
        req::SET_PAGE_SIZE => &[IN_SET_PAGE_SIZE],
        req::SET_DENSITY => &[IN_SET_DENSITY],
        req::SET_LABEL_TYPE => &[IN_SET_LABEL_TYPE],
        req::PRINTER_INFO => &[
            IN_PRINTER_INFO_DENSITY,
            IN_PRINTER_INFO_SPEED,
            IN_PRINTER_INFO_LABEL_TYPE,
            IN_PRINTER_INFO_LANGUAGE,
            IN_PRINTER_INFO_AUTO_SHUTDOWN_TIME,
            IN_PRINTER_INFO_MODEL_ID,
            IN_PRINTER_INFO_SOFTWARE_VERSION,
            IN_PRINTER_INFO_CHARGE_LEVEL,
            IN_PRINTER_INFO_SERIAL_NUMBER,
            IN_PRINTER_INFO_HARDWARE_VERSION,
            IN_PRINTER_INFO_BLUETOOTH_ADDRESS,
            IN_PRINTER_INFO_PRINT_MODE,
            IN_PRINTER_INFO_AREA,
        ],
        req::CONNECT => &[IN_CONNECT],
        req::HEARTBEAT => &[
            IN_HEARTBEAT_ADVANCED1,
            IN_HEARTBEAT_BASIC,
            IN_HEARTBEAT_UNKNOWN,
            IN_HEARTBEAT_ADVANCED2,
        ],
        req::CANCEL_PRINT => &[IN_CANCEL_PRINT],
        req::PRINTER_RESET => &[IN_PRINTER_RESET],
        req::PRINT_TEST_PAGE => &[IN_PRINT_TEST_PAGE],
        req::SET_AUTO_SHUTDOWN_TIME => &[IN_SET_AUTO_SHUTDOWN_TIME],
        req::SOUND_SETTINGS => &[IN_SOUND_SETTINGS],
        req::CALIBRATE_HEIGHT => &[IN_CALIBRATE_HEIGHT],
        req::GET_PRINT_QUALITY => &[IN_GET_PRINT_QUALITY],
        req::PRINTER_CHECK_LINE => &[IN_PRINTER_CHECK_LINE],
        req::WRITE_RFID => &[IN_WRITE_RFID],
        // These are fire-and-forget (never answered).
        req::PRINT_BITMAP_ROW | req::PRINT_BITMAP_ROW_INDEXED | req::PRINT_EMPTY_ROW => &[],
        // Everything unknown: tolerant default — respond with cmd+1.
        _ => &[],
    }
}

/// Utility be16 helpers for packet payloads.
pub mod be {
    #[inline]
    pub fn u16(v: u16) -> [u8; 2] {
        v.to_be_bytes()
    }

    #[inline]
    pub fn u32(v: u32) -> [u8; 4] {
        v.to_be_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_simple_packet_matches_reference() {
        // Reference: `55 55 1a 01 01 1a aa aa` (RfidInfo with XOR checksum == cmd).
        let frame = encode(req::RFID_INFO, &[1], false).unwrap();
        assert_eq!(frame, vec![0x55, 0x55, 0x1a, 0x01, 0x01, 0x1a, 0xaa, 0xaa]);
    }

    #[test]
    fn connect_has_prefix() {
        let frame = encode(req::CONNECT, &[1], true).unwrap();
        assert_eq!(frame[0], 0x03);
        assert_eq!(
            &frame[1..],
            &[0x55, 0x55, 0xc1, 0x01, 0x01, 0xc1, 0xaa, 0xaa]
        );
    }

    #[test]
    fn encode_decode_roundtrip() {
        let payload: Vec<u8> = (0..32).collect();
        let frame = encode(0x85, &payload, false).unwrap();
        let got = FrameParser::new().feed(&frame);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].cmd, 0x85);
        assert_eq!(got[0].payload, payload);

        let frame2 = encode(0x85, &payload, true).unwrap();
        let got2 = FrameParser::new().feed(&frame2);
        assert_eq!(got2.len(), 1);
        assert_eq!(got2[0].cmd, 0x85);
    }

    #[test]
    fn parser_resyncs_on_garbage() {
        // Garbage must not end in 0x55 0x55 or it forms a fake frame head.
        let mut buf = vec![0x00, 0xff, 0x42]; // run of garbage then partial head
        let frame = encode(req::HEARTBEAT, &[1], false).unwrap();
        buf.extend_from_slice(&frame);
        buf.extend_from_slice(&[0x42, 0x42, 0x42]); // trailing garbage
        let frames = FrameParser::new().feed(&buf);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].cmd, req::HEARTBEAT);
    }

    #[test]
    fn parser_handles_split_chunks() {
        let frame = encode(0x21, &[5], false).unwrap();
        let mut parser = FrameParser::new();
        assert!(parser.feed(&frame[..3]).is_empty());
        assert!(parser.feed(&frame[3..5]).is_empty());
        let frames = parser.feed(&frame[5..]);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].cmd, 0x21);
    }

    #[test]
    fn payload_too_large_is_rejected() {
        assert!(encode(0x85, &vec![0u8; 256], false).is_err());
    }
}
