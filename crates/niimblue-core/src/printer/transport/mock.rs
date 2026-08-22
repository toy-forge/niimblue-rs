//! In-memory mock transport for tests.
//!
//! The mock echoes every written frame back as a canned response (mapping the
//! request to its expected response per the protocol table) unless the test
//! installs a custom handler, so protocol sequences can be exercised
//! end-to-end without hardware. Test-only (`#[cfg(test)]` in the parent).

use std::sync::Arc;

use parking_lot::Mutex;

use crate::error::{Error, Result};
use crate::printer::packet::{self, Frame};

use super::Transport;

/// Scripted answer: given a request frame, produce a response payload.
/// Returning `None` means "no response" (e.g. one-way commands).
pub type Handler = Arc<dyn Fn(&Frame) -> Option<Vec<u8>> + Send + Sync>;

/// Handle owned by the test to control the mock and observe writes.
pub struct MockHandle {
    writes: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl MockHandle {
    /// All raw bytes written by the printer core (frames chunks).
    pub fn written(&self) -> Vec<Vec<u8>> {
        self.writes.lock().clone()
    }

    /// All written frames, decoded.
    pub fn written_frames(&self) -> Vec<Frame> {
        let mut parser = packet::FrameParser::new();
        self.written()
            .iter()
            .flat_map(|chunk| parser.feed(chunk))
            .collect()
    }
}

pub struct MockTransport {
    rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    tx: tokio::sync::mpsc::Sender<Vec<u8>>,
    writes: Arc<Mutex<Vec<Vec<u8>>>>,
    handler: Arc<Mutex<Option<Handler>>>,
}

/// Create a mock transport plus its handle.
pub fn new() -> (MockHandle, Box<dyn Transport>) {
    let (tx, rx) = tokio::sync::mpsc::channel(64);
    let writes = Arc::new(Mutex::new(Vec::new()));
    let handler = Arc::new(Mutex::new(None));
    (
        MockHandle {
            writes: writes.clone(),
        },
        Box::new(MockTransport {
            rx,
            tx,
            writes,
            handler,
        }),
    )
}

impl MockTransport {
    fn deliver(&self, cmd: u8, payload: &[u8]) {
        // Responses are never prefixed with the connect 0x03 byte.
        if let Ok(frame) = packet::encode(cmd, payload, false) {
            let _ = self.tx.try_send(frame);
        }
    }
}

#[async_trait::async_trait]
impl Transport for MockTransport {
    fn description(&self) -> String {
        "mock".into()
    }

    async fn write(&mut self, data: &[u8]) -> Result<()> {
        self.writes.lock().push(data.to_vec());
        for frame in packet::FrameParser::new().feed(data) {
            let handler = self.handler.lock().clone();
            let reply = match handler {
                Some(h) => h(&frame).map(|payload| (response_cmd(&frame), payload)),
                None => {
                    let cmd = response_cmd(&frame);
                    (cmd != 0).then(|| (cmd, default_payload(&frame)))
                }
            };
            if let Some((cmd, payload)) = reply {
                self.deliver(cmd, &payload);
            }
        }
        Ok(())
    }

    async fn read(&mut self) -> Result<Vec<u8>> {
        self.rx
            .recv()
            .await
            .ok_or_else(|| Error::Transport("mock stream closed".into()))
    }

    async fn close(&mut self) {}
}

/// Response command id for a request frame (info requests map by sub-type).
fn response_cmd(frame: &Frame) -> u8 {
    use packet::{info_type, req, resp};
    if frame.cmd == req::PRINTER_INFO {
        return match frame.payload.first() {
            Some(&info_type::MODEL_ID) => resp::IN_PRINTER_INFO_MODEL_ID,
            Some(&info_type::SOFTWARE_VERSION) => resp::IN_PRINTER_INFO_SOFTWARE_VERSION,
            Some(&info_type::SERIAL_NUMBER) => resp::IN_PRINTER_INFO_SERIAL_NUMBER,
            Some(&info_type::HARDWARE_VERSION) => resp::IN_PRINTER_INFO_HARDWARE_VERSION,
            Some(&info_type::BLUETOOTH_ADDRESS) => resp::IN_PRINTER_INFO_BLUETOOTH_ADDRESS,
            Some(&info_type::BATTERY_CHARGE_LEVEL) => resp::IN_PRINTER_INFO_CHARGE_LEVEL,
            Some(&info_type::LABEL_TYPE) => resp::IN_PRINTER_INFO_LABEL_TYPE,
            _ => resp::IN_PRINTER_INFO_DENSITY,
        };
    }
    packet::expected_responses(frame.cmd)
        .first()
        .copied()
        .unwrap_or(0)
}

/// Canned response payloads for the default echo.
fn default_payload(frame: &Frame) -> Vec<u8> {
    use packet::{info_type, req};
    match frame.cmd {
        req::HEARTBEAT => {
            // Heartbeat Advanced1 response (10 bytes: lid closed + 100%).
            vec![0x01, 0x04]
                .into_iter()
                .chain(std::iter::repeat_n(0u8, 8))
                .collect()
        }
        req::PRINTER_INFO => match frame.payload.first() {
            Some(&info_type::MODEL_ID) => vec![0x00, 0x02], // D11 (512)
            Some(&info_type::SOFTWARE_VERSION) => vec![0x01, b'1', b'.', b'0'],
            Some(&info_type::SERIAL_NUMBER) => vec![0x01, b'0', b'0', b'0', b'0'],
            Some(&info_type::HARDWARE_VERSION) => vec![0x01, b'1', b'.', b'0'],
            Some(&info_type::BATTERY_CHARGE_LEVEL) => vec![0x04],
            Some(&info_type::LABEL_TYPE) => vec![0x01],
            _ => vec![0x01],
        },
        req::PRINT_STATUS => vec![0x00, 0x01, 0x64, 0x64], // page 1, done
        // Connect results: 2 = "ConnectedNew" (protocol version 2 → D110 task).
        req::CONNECT => vec![0x02],
        _ => vec![0x01],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn mock_echo_responds_after_write() {
        let (_handle, mut transport) = new();
        let frame = packet::encode(packet::req::SET_DENSITY, &[3], false).unwrap();
        transport.write(&frame).await.unwrap();
        let got = transport.read().await.unwrap();
        assert_eq!(got[0], 0x55);
        assert_eq!(got[2], packet::resp::IN_SET_DENSITY);
    }
}
