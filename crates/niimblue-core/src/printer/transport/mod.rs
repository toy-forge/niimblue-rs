//! Printer transports: Bluetooth LE, USB serial and an in-memory mock.
//!
//! A [`Transport`] is a raw byte pipe: the protocol layer writes encoded
//! frames via `write` and reads whatever bytes arrive (`read` returns at least
//! one byte; frames are assembled by `packet::FrameParser`).

use crate::error::Result;
pub use crate::model::TransportKind;

pub mod ble;
#[cfg(test)]
pub mod mock;
pub mod serial;

/// Raw byte pipe to the printer.
#[async_trait::async_trait]
pub trait Transport: Send {
    /// Human readable description of the underlying device.
    fn description(&self) -> String;

    /// Write raw bytes (may be partial or a full frame).
    async fn write(&mut self, data: &[u8]) -> Result<()>;

    /// Read raw bytes; resolves as soon as at least one byte is available.
    async fn read(&mut self) -> Result<Vec<u8>>;

    /// Closes the connection.
    async fn close(&mut self);
}

/// Connect to a BLE printer. `device_id` (MAC / UUID) or a partial name
/// selects the target; `None` picks the first NIIMBOT-looking candidate.
pub async fn connect_ble(device_id: Option<&str>) -> Result<Box<dyn Transport>> {
    ble::connect(device_id).await
}

/// List currently attached COM ports (devices, e.g. `/dev/cu.wchusbserial*`).
pub fn list_serial_ports() -> Vec<String> {
    serial::list_ports()
}

/// Open a serial connection.
pub async fn connect_serial(port: &str, baud_rate: u32) -> Result<Box<dyn Transport>> {
    serial::open(port, baud_rate).await
}
