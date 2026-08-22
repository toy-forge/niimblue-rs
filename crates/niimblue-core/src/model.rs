//! Shared data models.
//!
//! These types are plain serde-serializable values shared between the UI,
//! the printer core and the HTTP server. No gpui or printer internals leak
//! into these definitions.

use serde::{Deserialize, Serialize};

/// Connection state exposed to UI / API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionState {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Error,
}

/// Physical transport used to talk to the printer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransportKind {
    /// Bluetooth LE (btleplug).
    Bt,
    /// USB serial CDC (serialport).
    Serial,
}

/// Printer information fetched from the device.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PrinterInfo {
    pub model: String,
    pub model_id: Option<u32>,
    pub serial_number: Option<String>,
    pub hardware_version: Option<String>,
    pub software_version: Option<String>,
    pub bluetooth_address: Option<String>,
    pub label_type: Option<u8>,
}

/// Heartbeat payload.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct HeartbeatData {
    /// 0-100 or 0-4 depending on printer firmware.
    pub charge_level: Option<u8>,
    /// Lid/paper state.
    pub lid_closed: Option<bool>,
    pub paper_inserted: Option<bool>,
    /// Paper insert with gaps or not (interpretation is model-specific).
    pub paper_with_gaps: Option<bool>,
    /// Ribbon installed (for ribbon printers).
    pub ribbon_inserted: Option<bool>,
}

/// A printer status snapshot published by the printer core.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeviceStatus {
    pub state: ConnectionState,
    pub transport: Option<TransportKind>,
    pub name: Option<String>,
    pub info: PrinterInfo,
    pub heartbeat: HeartbeatData,
    pub heartbeat_failures: u32,
    /// Last error message (human readable).
    pub error: Option<String>,
}

/// Supported paper sizes (mm).
///
/// Provides the same preselection the Node version ships as default presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaperSize {
    pub width_mm: u32,
    pub height_mm: u32,
    /// Print direction: "left" — horizontal, printer head sweeps the wide side
    /// (D11/D110 style); "top" — vertical (B1/B21 style).
    pub direction: PrintDirection,
}

impl PaperSize {
    pub const fn new(width_mm: u32, height_mm: u32, direction: PrintDirection) -> Self {
        Self {
            width_mm,
            height_mm,
            direction,
        }
    }
}

/// In the Node version `printDirection` ("left" | "top").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum PrintDirection {
    #[default]
    Left,
    Top,
}

/// Common label presets (reference: `DEFAULT_LABEL_PRESETS` in Node version).
pub const DEFAULT_PAPER_SIZES: &[PaperSize] = &[
    PaperSize::new(40, 12, PrintDirection::Left),
    PaperSize::new(50, 30, PrintDirection::Top),
    PaperSize::new(30, 20, PrintDirection::Left),
    PaperSize::new(30, 15, PrintDirection::Left),
];

/// Post-processing performed on the rendered label bitmap before printing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[derive(Default)]
pub enum PostProcess {
    /// Simple binary threshold.
    #[default]
    Threshold,
    /// Error diffusion (Atkinson, matches the Node default "dither").
    Dither,
    /// Ordered Bayer matrices 2x2 / 4x4 / 8x8.
    Bayer2,
    Bayer4,
    Bayer8,
    FloydSteinberg,
    Jjn,
    Stucki,
}

/// Print parameters configured in UI and used by HTTP `POST /api/print`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PrintParams {
    /// Print head density, model-dependent range (usually 1..=20, see
    /// [`crate::printer::model_meta`]).
    pub density: u8,
    /// Speed class: 0 = low/high quality, 1 = high/faster (reference: Node
    /// `speed` option, only two values are supported by the protocol).
    pub speed: u8,
    /// Quantity of copies.
    pub quantity: u32,
    /// Post processing applied to rasterized content.
    #[serde(default)]
    pub post_process: PostProcess,
}

impl Default for PrintParams {
    fn default() -> Self {
        Self {
            density: 3,
            speed: 1,
            quantity: 1,
            post_process: PostProcess::Threshold,
        }
    }
}

/// Job lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobStatus {
    Queued,
    Printing,
    /// Wait feeding in progress.
    Feeding,
    Done,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
}

/// A print job. One job prints one rasterized label `quantity` times.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub status: JobStatus,
    pub progress: f32,
    /// Total pages printed so far (status polling).
    pub pages_done: u32,
    /// Copy quantity requested.
    pub quantity: u32,
    pub created_at: u64,
    pub started_at: Option<u64>,
    pub finished_at: Option<u64>,
    pub error: Option<String>,
}

impl Job {
    pub fn new(id: String, quantity: u32) -> Self {
        Self {
            id,
            status: JobStatus::Queued,
            progress: 0.0,
            pages_done: 0,
            quantity,
            created_at: now_unix(),
            started_at: None,
            finished_at: None,
            error: None,
        }
    }

    pub fn fail(mut self, err: impl ToString) -> Self {
        self.status = JobStatus::Failed;
        self.error = Some(err.to_string());
        self.finished_at = Some(now_unix());
        self
    }
}

pub fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn job_serializes_roundtrip() {
        let job = Job::new("abc".into(), 2);
        let json = serde_json::to_string(&job).unwrap();
        let back: Job = serde_json::from_str(&json).unwrap();
        assert_eq!(back.id, "abc");
        assert_eq!(back.status, JobStatus::Queued);
    }
}
