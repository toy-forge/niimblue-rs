//! Printer core: a single long-running async task that owns the transport.
//!
//! Everything that talks to the printer goes through this loop, so the
//! transport is never shared concurrently. UI / HTTP server / job queue just
//! send commands via [`PrinterHandle`] and poll the published [`DeviceStatus`].

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::RwLock;
use tokio::sync::{mpsc, oneshot};

use crate::error::{Error, Result};
use crate::image::raster::EncodedImage;
use crate::model::{ConnectionState, DeviceStatus, HeartbeatData, PrinterInfo, TransportKind};

use super::model_meta::{self, ModelMeta};
use super::packet::{self, Frame};
use super::task::{self, PrintTaskKind};
use super::transport::Transport;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(6);
/// Upper bound for a whole print job on the wire (long labels can be slow).
const FINISH_TIMEOUT: Duration = Duration::from_secs(180);
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(3);
const HEARTBEAT_MAX_FAILURES: u32 = 5;

/// Commands accepted by the core loop.
pub enum CoreCmd {
    AttachTransport {
        transport: Box<dyn Transport>,
        kind: TransportKind,
        reply: oneshot::Sender<Result<()>>,
    },
    Disconnect {
        reply: oneshot::Sender<()>,
    },
    FetchInfo {
        reply: oneshot::Sender<Result<()>>,
    },
    Print {
        image: EncodedImage,
        quantity: u16,
        density: u8,
        speed: u8,
        label_type: u8,
        reply: oneshot::Sender<Result<()>>,
    },
    Cancel {
        reply: oneshot::Sender<()>,
    },
}

/// Shared, thread-safe printer status snapshot (reads from any context).
pub type SharedStatus = Arc<RwLock<DeviceStatus>>;

/// Handle to the printer core (cloneable, cheap).
#[derive(Clone)]
pub struct PrinterHandle {
    tx: mpsc::UnboundedSender<CoreCmd>,
    status: SharedStatus,
}

impl PrinterHandle {
    fn send_cmd(&self, cmd: CoreCmd) -> Result<()> {
        self.tx
            .send(cmd)
            .map_err(|_| Error::Internal("printer core stopped".into()))
    }

    pub fn status(&self) -> DeviceStatus {
        self.status.read().clone()
    }

    /// The shared status snapshot (cloneable across threads).
    pub fn shared_status(&self) -> SharedStatus {
        self.status.clone()
    }

    pub async fn connect(&self, kind: TransportKind, target: Option<String>) -> Result<()> {
        let transport = match kind {
            TransportKind::Bt => super::transport::connect_ble(target.as_deref()).await?,
            TransportKind::Serial => {
                let port = match target {
                    Some(p) => p,
                    None => super::transport::list_serial_ports()
                        .into_iter()
                        .next()
                        .ok_or_else(|| Error::InvalidInput("no serial ports found".into()))?,
                };
                super::transport::connect_serial(&port, super::transport::serial::DEFAULT_BAUD)
                    .await?
            }
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_cmd(CoreCmd::AttachTransport {
            transport,
            kind,
            reply: reply_tx,
        })?;
        reply_rx
            .await
            .map_err(|_| Error::Internal("printer core stopped".into()))?
    }

    pub async fn disconnect(&self) {
        let (reply_tx, reply_rx) = oneshot::channel();
        if self
            .send_cmd(CoreCmd::Disconnect { reply: reply_tx })
            .is_ok()
        {
            let _ = reply_rx.await;
        }
    }

    pub async fn fetch_info(&self) -> Result<()> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_cmd(CoreCmd::FetchInfo { reply: reply_tx })?;
        reply_rx
            .await
            .map_err(|_| Error::Internal("printer core stopped".into()))?
    }

    pub async fn print(
        &self,
        image: EncodedImage,
        quantity: u16,
        density: u8,
        speed: u8,
        label_type: u8,
    ) -> Result<()> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.send_cmd(CoreCmd::Print {
            image,
            quantity,
            density,
            speed,
            label_type,
            reply: reply_tx,
        })?;
        reply_rx
            .await
            .map_err(|_| Error::Internal("printer core stopped".into()))?
    }

    pub async fn cancel(&self) {
        let (reply_tx, reply_rx) = oneshot::channel();
        if self.send_cmd(CoreCmd::Cancel { reply: reply_tx }).is_ok() {
            let _ = reply_rx.await;
        }
    }
}

/// Spawn the core loop. Returns the handle. `initial` seeds the status.
pub fn spawn(runtime: &tokio::runtime::Handle, initial: DeviceStatus) -> PrinterHandle {
    let (tx, rx) = mpsc::unbounded_channel();
    let status = Arc::new(RwLock::new(initial));
    let core_status = status.clone();
    runtime.spawn(async move {
        let mut core = PrinterCore::new(core_status);
        core.run(rx).await;
    });
    PrinterHandle { tx, status }
}

struct PrinterCore {
    transport: Option<Box<dyn Transport>>,
    parser: packet::FrameParser,
    /// Frames received that no current request wanted (e.g. page-index
    /// notifications, stale heartbeats).
    pending: VecDeque<Frame>,
    status: SharedStatus,
    model_id: u32,
    meta: &'static ModelMeta,
    protocol_version: Option<u8>,
    info: PrinterInfo,
    heartbeat: HeartbeatData,
    heartbeat_enabled: bool,
    heartbeat_failures: u32,
    cancel_requested: bool,
}

impl PrinterCore {
    fn new(status: SharedStatus) -> Self {
        Self {
            transport: None,
            parser: packet::FrameParser::new(),
            pending: VecDeque::new(),
            status,
            model_id: 0,
            meta: &model_meta::FALLBACK_META,
            protocol_version: None,
            info: PrinterInfo::default(),
            heartbeat: HeartbeatData::default(),
            heartbeat_enabled: false,
            heartbeat_failures: 0,
            cancel_requested: false,
        }
    }

    async fn run(&mut self, mut rx: mpsc::UnboundedReceiver<CoreCmd>) {
        let mut heartbeat_tick = tokio::time::interval(HEARTBEAT_INTERVAL);
        heartbeat_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                cmd = rx.recv() => {
                    match cmd {
                        Some(cmd) => {
                            self.handle_cmd(cmd).await;
                        }
                        None => break,
                    }
                }
                _ = heartbeat_tick.tick() => {
                    if self.transport.is_some() && self.heartbeat_enabled
                        && let Err(e) = self.tick_heartbeat().await {
                            self.heartbeat_failures += 1;
                            if self.heartbeat_failures >= HEARTBEAT_MAX_FAILURES {
                                if let Some(mut t) = self.transport.take() {
                                    t.close().await;
                                }
                                self.set_error(format!("heartbeat failed after {HEARTBEAT_MAX_FAILURES} attempts: {e}"));
                            }
                        }
                }
            }
        }
    }

    async fn handle_cmd(&mut self, cmd: CoreCmd) {
        match cmd {
            CoreCmd::AttachTransport {
                transport,
                kind,
                reply,
            } => {
                let result = self.attach_transport(transport, kind).await;
                let _ = reply.send(result);
            }
            CoreCmd::Disconnect { reply } => {
                self.force_disconnect().await;
                let _ = reply.send(());
            }
            CoreCmd::FetchInfo { reply } => {
                let _ = reply.send(self.fetch_info().await);
            }
            CoreCmd::Print {
                image,
                quantity,
                density,
                speed,
                label_type,
                reply,
            } => {
                let result = self
                    .execute_print(&image, quantity, density, speed, label_type)
                    .await;
                let _ = reply.send(result);
            }
            CoreCmd::Cancel { reply } => {
                self.cancel_requested = true;
                let _ = reply.send(());
            }
        }
    }

    fn set_error(&mut self, message: String) {
        {
            let mut s = self.status.write();
            s.state = ConnectionState::Error;
            s.error = Some(message);
        }
    }

    fn is_connected(&self) -> Result<()> {
        if self.transport.is_none() {
            return Err(Error::NotConnected);
        }
        Ok(())
    }

    /// Run the connect packet negotiation once the transport is attached.
    async fn attach_transport(
        &mut self,
        transport: Box<dyn Transport>,
        kind: TransportKind,
    ) -> Result<()> {
        // Drop any previous connection.
        if let Some(mut old) = self.transport.take() {
            old.close().await;
        }
        self.parser = packet::FrameParser::new();
        self.pending.clear();
        self.info = PrinterInfo::default();
        self.heartbeat = HeartbeatData::default();
        self.heartbeat_failures = 0;
        self.model_id = 0;
        self.meta = &model_meta::FALLBACK_META;
        self.protocol_version = None;

        let name = transport.description();
        self.transport = Some(transport);
        if let Err(e) = self.negotiate().await {
            if let Some(mut t) = self.transport.take() {
                t.close().await;
            }
            return Err(e);
        }

        *self.status.write() = DeviceStatus {
            state: ConnectionState::Connected,
            transport: Some(kind),
            name: Some(name),
            info: self.info.clone(),
            heartbeat: self.heartbeat.clone(),
            heartbeat_failures: 0,
            error: None,
        };
        self.heartbeat_enabled = true;
        Ok(())
    }

    async fn negotiate(&mut self) -> Result<()> {
        // Connect packet is prefixed with 0x03.
        let resp = self
            .request_packet(packet::req::CONNECT, &[1], true)
            .await?;
        let result = resp.payload.first().copied().unwrap_or(0);
        match result {
            1..=4 => {
                self.protocol_version = Some(result);
            }
            0 => {
                return Err(Error::InvalidResponse {
                    cmd: packet::req::CONNECT,
                    detail: "printer reported disconnect".into(),
                });
            }
            _ => {
                return Err(Error::InvalidResponse {
                    cmd: packet::req::CONNECT,
                    detail: format!("connect result {result}"),
                });
            }
        }
        self.fetch_info().await
    }

    async fn force_disconnect(&mut self) {
        if let Some(mut t) = self.transport.take() {
            t.close().await;
        }
        self.heartbeat_enabled = false;
        self.pending.clear();
        self.parser = packet::FrameParser::new();
        *self.status.write() = DeviceStatus {
            state: ConnectionState::Disconnected,
            transport: None,
            name: None,
            info: PrinterInfo::default(),
            heartbeat: HeartbeatData::default(),
            heartbeat_failures: 0,
            error: None,
        };
    }

    // ---- protocol helpers -------------------------------------------------

    /// Send a request and wait for its response payload.
    async fn request(&mut self, cmd: u8, payload: &[u8]) -> Result<Vec<u8>> {
        self.request_packet(cmd, payload, false)
            .await
            .map(|f| f.payload)
    }

    async fn request_packet(&mut self, cmd: u8, payload: &[u8], connect: bool) -> Result<Frame> {
        self.is_connected()?;
        let encoded = packet::encode(cmd, payload, connect)?;
        self.transport.as_mut().unwrap().write(&encoded).await?;
        let expected = packet::expected_responses(cmd);
        if expected.is_empty() {
            // Fire-and-forget.
            return Ok(Frame {
                cmd,
                payload: Vec::new(),
            });
        }
        self.recv_for(expected, REQUEST_TIMEOUT).await
    }

    /// Wait for one of `expected` response command ids; mismatched frames are
    /// parked in `pending`.
    async fn recv_for(&mut self, expected: &[u8], timeout: Duration) -> Result<Frame> {
        tokio::time::timeout(timeout, async {
            loop {
                if let Some(frame) = self.pending.pop_front() {
                    if expected.contains(&frame.cmd) {
                        return Ok(frame);
                    }
                    continue;
                }
                if let Some(chunk) = self.read_chunk().await? {
                    for frame in self.parser.feed(&chunk) {
                        if expected.contains(&frame.cmd) {
                            return Ok(frame);
                        }
                        self.pending.push_back(frame);
                    }
                } else {
                    return Err(Error::Transport("transport closed".into()));
                }
            }
            #[allow(unreachable_code)]
            Err(Error::Timeout {
                cmd: *expected.first().unwrap_or(&0),
            })
        })
        .await
        .map_err(|_| Error::Timeout {
            cmd: *expected.first().unwrap_or(&0),
        })?
    }

    /// Read from transport; returns None when the stream is closed.
    async fn read_chunk(&mut self) -> Result<Option<Vec<u8>>> {
        match self.transport.as_mut().unwrap().read().await {
            Ok(chunk) => Ok(Some(chunk)),
            Err(Error::Transport(msg)) if msg.contains("closed") => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Pop a pending frame matching a predicate (with timeout).
    async fn wait_for(
        &mut self,
        cmd: u8,
        predicate: impl Fn(&[u8]) -> bool,
        timeout: Duration,
    ) -> Result<Frame> {
        tokio::time::timeout(timeout, async {
            loop {
                if let Some(frame) = self.pending.pop_front() {
                    if frame.cmd == cmd && predicate(&frame.payload) {
                        return Ok(frame);
                    }
                    continue;
                }
                if let Some(chunk) = self.read_chunk().await? {
                    for frame in self.parser.feed(&chunk) {
                        if frame.cmd == cmd && predicate(&frame.payload) {
                            return Ok(frame);
                        }
                        self.pending.push_back(frame);
                    }
                } else {
                    return Err(Error::Transport("transport closed".into()));
                }
            }
        })
        .await
        .map_err(|_| Error::Timeout { cmd })?
    }

    // ---- info / heartbeat --------------------------------------------------

    async fn fetch_info(&mut self) -> Result<()> {
        self.is_connected()?;
        // Model id first (drives the meta).
        if let Ok(frame) = self
            .request_packet(
                packet::req::PRINTER_INFO,
                &[packet::info_type::MODEL_ID],
                false,
            )
            .await
        {
            let model_id = parse_model_id(&frame.payload);
            if model_id > 0 {
                self.model_id = model_id;
                self.meta = model_meta::find_model(model_id);
                self.info.model_id = Some(model_id);
                self.info.model = self.meta.name.to_string();
            }
        }

        let text_info = [
            (packet::info_type::SERIAL_NUMBER, "serial"),
            (packet::info_type::HARDWARE_VERSION, "hardware"),
            (packet::info_type::SOFTWARE_VERSION, "software"),
            (packet::info_type::BLUETOOTH_ADDRESS, "ble_addr"),
        ];
        for (ty, field) in text_info {
            if let Ok(frame) = self
                .request_packet(packet::req::PRINTER_INFO, &[ty], false)
                .await
            {
                let value = payload_to_string(&frame.payload);
                match field {
                    "serial" => self.info.serial_number = value,
                    "hardware" => self.info.hardware_version = value,
                    "software" => self.info.software_version = value,
                    "ble_addr" => self.info.bluetooth_address = value,
                    _ => {}
                }
            }
        }
        if let Ok(frame) = self
            .request_packet(
                packet::req::PRINTER_INFO,
                &[packet::info_type::LABEL_TYPE],
                false,
            )
            .await
        {
            self.info.label_type = frame.payload.first().copied();
        }
        // Battery level via info request as an initial value.
        if let Ok(frame) = self
            .request_packet(
                packet::req::PRINTER_INFO,
                &[packet::info_type::BATTERY_CHARGE_LEVEL],
                false,
            )
            .await
            && let Some(&v) = frame.payload.first()
        {
            self.heartbeat.charge_level = Some(v);
        }
        Ok(())
    }

    async fn tick_heartbeat(&mut self) -> Result<()> {
        // Advanced2 (protocol >= 3) or Advanced1.
        let ty = if self.protocol_version.unwrap_or(1) >= 3 {
            packet::heartbeat_type::ADVANCED2
        } else {
            packet::heartbeat_type::ADVANCED1
        };
        let frame = self
            .request_packet(packet::req::HEARTBEAT, &[ty], false)
            .await?;
        let hb = parse_heartbeat(frame.cmd, &frame.payload);
        self.heartbeat = hb;
        self.heartbeat_failures = 0;
        Ok(())
    }

    // ---- printing -----------------------------------------------------------

    async fn execute_print(
        &mut self,
        image: &EncodedImage,
        quantity: u16,
        density: u8,
        speed: u8,
        label_type: u8,
    ) -> Result<()> {
        self.is_connected()?;
        self.heartbeat_enabled = false; // heartbeat pauses during print

        let task = model_meta::print_task_for(self.model_id, self.protocol_version);
        let density = density.clamp(self.meta.density_min, self.meta.density_max);

        let init = task::init_packets(task, quantity, 0, speed, density, label_type);
        for (cmd, payload) in init {
            self.request(cmd, &payload).await?;
        }

        let plan = task::page_plan(task, image, quantity, self.meta.printhead_pixels)?;

        if plan.one_way_status {
            // D110M_v4 quirk: one-way PrintStatus to wake the printer.
            let p = packet::encode(packet::req::PRINT_STATUS, &[1], false)?;
            self.transport.as_mut().unwrap().write(&p).await?;
        }

        // B21-family tasks have no quantity field on the wire: each copy is
        // the whole page sequence. Other tasks encode quantity in the page
        // size / quantity packets and let the printer repeat.
        let copies: u32 = if plan.loop_per_copy {
            u32::from(quantity).max(1)
        } else {
            1
        };

        for _ in 0..copies {
            if self.cancel_requested {
                self.cancel_requested = false;
                let _ = self.request(packet::req::CANCEL_PRINT, &[1]).await;
                return Err(Error::Transport("print cancelled".into()));
            }
            self.send_page_start(plan.retry_page_start).await?;
            for (cmd, payload) in &plan.packets {
                self.request(*cmd, payload).await?;
            }
        }

        // Wait until the printer physically finished feeding.
        let result = self.wait_finish(task, quantity).await;

        // Always close the job with a PrintEnd packet.
        let _ = self.request(packet::req::PRINT_END, &[1]).await;
        self.heartbeat_enabled = true;
        result
    }

    async fn send_page_start(&mut self, retry: bool) -> Result<()> {
        let resp = self
            .request_packet(packet::req::PAGE_START, &[1], false)
            .await?;
        let ok = resp.payload.first().copied().unwrap_or(0) == 1;
        if !ok && retry {
            // B21_L2B: retry a few times before giving up.
            for _ in 0..5 {
                tokio::time::sleep(Duration::from_millis(500)).await;
                let resp = self
                    .request_packet(packet::req::PAGE_START, &[1], false)
                    .await?;
                if resp.payload.first().copied().unwrap_or(0) == 1 {
                    return Ok(());
                }
            }
            return Err(Error::InvalidResponse {
                cmd: packet::req::PAGE_START,
                detail: "printer refused page start".into(),
            });
        }
        if !ok && !retry {
            // Reference behavior: pageStart refused means printing will not
            // happen; treat like B21_L2B's harder case.
            return Err(Error::InvalidResponse {
                cmd: packet::req::PAGE_START,
                detail: "printer refused page start".into(),
            });
        }
        Ok(())
    }

    async fn wait_finish(&mut self, task: PrintTaskKind, quantity: u16) -> Result<()> {
        match task {
            PrintTaskKind::D11V1 => {
                // Wait for the unsolicited page-index notification.
                self.wait_for(
                    packet::resp::IN_PRINTER_PAGE_INDEX,
                    |p| p.len() >= 2 && u16::from_be_bytes([p[0], p[1]]) == quantity,
                    FINISH_TIMEOUT,
                )
                .await
                .map(|_| ())
            }
            PrintTaskKind::B21V1 => {
                // PrintEnd poll: resolve when the printer answers "done".
                self.poll_until(500, |core| {
                    Box::pin(async move {
                        let resp = core.request(packet::req::PRINT_END, &[1]).await?;
                        Ok(resp.first().copied().unwrap_or(0) == 1)
                    })
                })
                .await
            }
            PrintTaskKind::B21L2B => {
                // PageEnd retry: same idea as B21V1.
                self.poll_until(500, |core| {
                    Box::pin(async move {
                        let resp = core.request(packet::req::PAGE_END, &[1]).await?;
                        Ok(resp.first().copied().unwrap_or(0) == 1)
                    })
                })
                .await
            }
            _ => {
                // Status poll (B1/D110/D110MV4/H1S): done when page == quantity.
                self.poll_until(300, |core| {
                    Box::pin(async move {
                        let resp = core.request(packet::req::PRINT_STATUS, &[1]).await?;
                        if resp.len() == 10 && resp[8] != 0 {
                            return Err(Error::Printer(format!(
                                "printer status error 0x{:02x}",
                                resp[8]
                            )));
                        }
                        let page = u16::from_be_bytes([resp[0], resp[1]]);
                        Ok(page >= quantity)
                    })
                })
                .await
            }
        }
    }

    /// Poll `f` every `interval` until it returns Ok(true); forward errors.
    async fn poll_until(
        &mut self,
        interval_ms: u64,
        mut f: impl FnMut(&mut Self) -> PollFuture<'_>,
    ) -> Result<()> {
        tokio::time::timeout(FINISH_TIMEOUT, async {
            loop {
                let done = f(self).await?;
                if done {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(interval_ms)).await;
            }
        })
        .await
        .map_err(|_| Error::Timeout {
            cmd: packet::req::PRINT_STATUS,
        })?
    }
}

/// A boxed poll body borrowing the core.
type PollFuture<'a> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<bool>> + Send + 'a>>;

/// Parse the model id from the info response.
///
/// The 2-byte form is little endian (`[0x00, 0x09]` = 2304 = D110); older
/// firmware reports the model index in a single byte, scaled by 256
/// (`[0x02]` = 512 = D11).
fn parse_model_id(payload: &[u8]) -> u32 {
    match payload {
        [b] => u32::from(*b) << 8,
        [lo, hi] => u32::from(*lo) | (u32::from(*hi) << 8),
        _ => 0,
    }
}

/// Info responses carry ASCII text after a leading column count byte.
fn payload_to_string(payload: &[u8]) -> Option<String> {
    let bytes = payload
        .iter()
        .skip(if payload.first().is_some_and(|b| *b > 0 && *b <= 32) {
            1
        } else {
            0
        });
    let string: String = bytes
        .filter_map(|b| char::from_u32(u32::from(*b)))
        .collect();
    if string.chars().any(|c| c.is_ascii_graphic()) {
        Some(string)
    } else {
        None
    }
}

/// Parse heartbeat response into [`HeartbeatData`].
fn parse_heartbeat(cmd: u8, payload: &[u8]) -> HeartbeatData {
    let mut data = HeartbeatData::default();
    if cmd == packet::resp::IN_HEARTBEAT_ADVANCED2 && payload.len() >= 9 {
        // Advanced2: skip 2, then charge, temp, lid, paper, rfid, ribbon...
        data.charge_level = payload.get(2).copied();
        data.lid_closed = payload.get(4).map(|v| *v != 0);
        data.paper_inserted = payload.get(5).map(|v| *v != 0);
        data.paper_with_gaps = payload.get(6).map(|v| *v != 0);
        data.ribbon_inserted = payload.get(8).map(|v| *v != 0);
    } else if payload.len() >= 10 {
        // Advanced1 family: lid closed, charge level.
        data.lid_closed = payload.first().map(|v| *v != 0);
        data.charge_level = payload.get(1).copied();
        if payload.len() >= 13 {
            data.paper_inserted = payload.get(2).map(|v| *v != 0);
            data.paper_with_gaps = payload.get(3).map(|v| *v != 0);
        }
    } else if !payload.is_empty() {
        data.charge_level = payload.first().copied();
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::printer::transport::mock;

    #[test]
    fn model_id_parsing() {
        assert_eq!(parse_model_id(&[0x00, 0x09]), 2304); // D110 (LE)
        assert_eq!(parse_model_id(&[0x00, 0x02]), 512); // D11 (LE)
        assert_eq!(parse_model_id(&[0x02]), 512); // D11 (1-byte index ×256)
        assert_eq!(parse_model_id(&[0x00]), 0);
    }

    #[test]
    fn heartbeat_advanced1_parse() {
        // 10-byte Advanced1: lid closed, 75% charge.
        let hb = parse_heartbeat(
            packet::resp::IN_HEARTBEAT_ADVANCED1,
            &[1, 3, 0, 0, 0, 0, 0, 0, 0, 0],
        );
        assert_eq!(hb.lid_closed, Some(true));
        assert_eq!(hb.charge_level, Some(3));
    }

    #[test]
    fn heartbeat_advanced2_parse() {
        let payload = vec![0, 0, 4, 0, 1, 1, 1, 1, 1, 0];
        let hb = parse_heartbeat(packet::resp::IN_HEARTBEAT_ADVANCED2, &payload);
        assert_eq!(hb.charge_level, Some(4));
        assert_eq!(hb.lid_closed, Some(true));
        assert_eq!(hb.paper_inserted, Some(true));
        assert_eq!(hb.ribbon_inserted, Some(true));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn connect_negotiation_with_mock() {
        let runtime = tokio::runtime::Handle::current();
        let handle = spawn(&runtime, DeviceStatus::default());
        let (mock_handle, transport) = mock::new();

        {
            let status = handle.status();
            assert_eq!(status.state, ConnectionState::Disconnected);
        }

        let (tx, rx) = oneshot::channel();
        handle
            .send_cmd(CoreCmd::AttachTransport {
                transport,
                kind: TransportKind::Bt,
                reply: tx,
            })
            .unwrap();
        rx.await
            .unwrap()
            .expect("negotiation with mock should pass");

        let status = handle.status();
        assert_eq!(status.state, ConnectionState::Connected);
        assert_eq!(status.info.model_id, Some(512)); // D11 from mock model id
        assert_eq!(status.info.model, "D11");
        assert_eq!(status.heartbeat.charge_level, Some(4));

        let frames = mock_handle.written_frames();
        assert!(
            frames.iter().any(|f| f.cmd == packet::req::CONNECT),
            "connect packet must be sent first"
        );
        assert!(
            frames.iter().any(|f| f.cmd == packet::req::PRINTER_INFO),
            "printer info must be fetched"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn full_print_flow_with_mock() {
        let runtime = tokio::runtime::Handle::current();
        let handle = spawn(&runtime, DeviceStatus::default());
        let (mock_handle, transport) = mock::new();

        let (tx, rx) = oneshot::channel();
        handle
            .send_cmd(CoreCmd::AttachTransport {
                transport,
                kind: TransportKind::Bt,
                reply: tx,
            })
            .unwrap();
        rx.await.unwrap().unwrap();

        // A small 24x8 dot image (D11 head is 96 dots).
        let image = EncodedImage {
            cols: 8,
            rows: 2,
            parts: vec![
                crate::image::raster::RowPart::Void { row: 0, repeat: 1 },
                crate::image::raster::RowPart::Pixels {
                    row: 1,
                    repeat: 1,
                    data: vec![0b0100_0000],
                    black: 1,
                },
            ],
        };
        let (ptx, prx) = oneshot::channel();
        handle
            .send_cmd(CoreCmd::Print {
                image,
                quantity: 1,
                density: 3,
                speed: 1,
                label_type: 1,
                reply: ptx,
            })
            .unwrap();
        prx.await.unwrap().expect("mock print should pass");

        let frames = mock_handle.written_frames();
        let cmds: Vec<u8> = frames.iter().map(|f| f.cmd).collect();
        assert!(cmds.contains(&packet::req::PRINT_START));
        assert!(cmds.contains(&packet::req::PAGE_START));
        assert!(cmds.contains(&packet::req::SET_PAGE_SIZE));
        assert!(cmds.contains(&packet::req::PRINT_QUANTITY));
        assert!(cmds.contains(&packet::req::PRINT_EMPTY_ROW));
        assert!(cmds.contains(&packet::req::PRINT_END));

        // The sparse row must use the indexed variant.
        assert!(cmds.contains(&packet::req::PRINT_BITMAP_ROW_INDEXED));
    }
}
