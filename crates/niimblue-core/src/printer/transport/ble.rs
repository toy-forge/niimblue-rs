//! Bluetooth Low Energy transport (btleplug on macOS/Windows/Linux).
//!
//! NIIMBOT printers expose a custom GATT service with one notification
//! characteristic used both for writing and receiving; the reference
//! implementation picks `notify && write-without-response`, which we mirror.

use std::time::Duration;

use btleplug::api::{
    Central as _, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter,
    WriteType,
};
use futures::stream::StreamExt;

use crate::error::{Error, Result};

use super::Transport;

/// Name fragments typical for NIIMBOT printed advertisement names.
const NIIMBOT_HINTS: &[&str] = &[
    "niimbot", "nii bot", "b1", "b21", "b11", "d110", "d11", "h1s", "m2", "m3", "k2", "k3", "s6",
    "a8", "a20", "b16", "b18", "betty", "d101", "jcb", "t2", "w-bt",
];

/// Picks the write capability that matches the firmware: prefer
/// `write-without-response` + notify (reference behavior), then plain write.
fn pick_characteristic(chars: &[Characteristic]) -> Option<Characteristic> {
    let prefer =
        |props: CharPropFlags| chars.iter().find(|c| c.properties.contains(props)).cloned();
    prefer(CharPropFlags::NOTIFY | CharPropFlags::WRITE_WITHOUT_RESPONSE)
        .or_else(|| prefer(CharPropFlags::NOTIFY | CharPropFlags::WRITE))
        .or_else(|| prefer(CharPropFlags::NOTIFY | CharPropFlags::WRITE_WITHOUT_RESPONSE))
}

pub struct BleTransport {
    peripheral: btleplug::platform::Peripheral,
    characteristic: Characteristic,
    rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    description: String,
}

#[async_trait::async_trait]
impl Transport for BleTransport {
    fn description(&self) -> String {
        self.description.clone()
    }

    async fn write(&mut self, data: &[u8]) -> Result<()> {
        self.peripheral
            .write(&self.characteristic, data, WriteType::WithoutResponse)
            .await
            .map_err(|e| Error::Transport(format!("ble write: {e}")))
    }

    async fn read(&mut self) -> Result<Vec<u8>> {
        match self.rx.recv().await {
            Some(chunk) => Ok(chunk),
            None => Err(Error::Transport("ble notification stream closed".into())),
        }
    }

    async fn close(&mut self) {
        let _ = self.peripheral.disconnect().await;
    }
}

async fn central() -> Result<btleplug::platform::Adapter> {
    let manager = btleplug::platform::Manager::new()
        .await
        .map_err(|e| Error::Transport(format!("ble manager: {e}")))?;
    manager
        .adapters()
        .await
        .map_err(|e| Error::Transport(format!("ble adapters: {e}")))?
        .into_iter()
        .next()
        .ok_or_else(|| Error::Transport("no bluetooth adapter found".into()))
}

fn name_hint_score(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    NIIMBOT_HINTS.iter().any(|hint| lower.contains(hint))
}

async fn periph_name(peripheral: &btleplug::platform::Peripheral) -> Option<String> {
    // A failure means the device is not yet discoverable, which we report as
    // "no name" so the caller can fall back to the id.
    peripheral.properties().await.ok().flatten()?.local_name
}

pub async fn connect(device_id: Option<&str>) -> Result<Box<dyn Transport>> {
    let central = central().await?;
    central
        .start_scan(ScanFilter::default())
        .await
        .map_err(|e| Error::Transport(format!("ble scan: {e}")))?;
    tokio::time::sleep(Duration::from_secs(3)).await;

    let candidates = central
        .peripherals()
        .await
        .map_err(|e| Error::Transport(format!("ble peripherals: {e}")))?;

    let selected = match device_id {
        Some(id) => candidates
            .iter()
            .find(|p| {
                p.id().to_string().trim_start_matches("bluetooth-") == id
                    || p.id().to_string() == id
            })
            .or_else(|| candidates.first())
            .ok_or_else(|| Error::Transport("ble selected device not found".into()))?,
        None => {
            let mut hinted = None;
            for p in &candidates {
                if periph_name(p).await.is_some_and(|n| name_hint_score(&n)) {
                    hinted = Some(p);
                    break;
                }
            }
            hinted
                .or_else(|| candidates.first())
                .ok_or_else(|| Error::Transport("no BLE printers found".into()))?
        }
    };
    central
        .stop_scan()
        .await
        .map_err(|e| Error::Transport(format!("ble scan stop: {e}")))?;

    let peripheral = selected.clone();
    peripheral
        .connect()
        .await
        .map_err(|e| Error::Transport(format!("ble connect: {e}")))?;
    peripheral
        .discover_services()
        .await
        .map_err(|e| Error::Transport(format!("ble service discovery: {e}")))?;

    let chars = peripheral.characteristics();
    let chars: Vec<Characteristic> = chars.into_iter().collect();
    let characteristic = pick_characteristic(&chars).ok_or_else(|| {
        Error::Transport("printer has no suitable write/notify characteristic".into())
    })?;

    peripheral
        .subscribe(&characteristic)
        .await
        .map_err(|e| Error::Transport(format!("ble subscribe: {e}")))?;

    let mut notifications = peripheral
        .notifications()
        .await
        .map_err(|e| Error::Transport(format!("ble notifications: {e}")))?;
    let (tx, rx) = tokio::sync::mpsc::channel(64);
    // Forward notifications into the read channel.
    let _sub = tokio::spawn(async move {
        while let Some(notification) = notifications.next().await {
            if tx.send(notification.value).await.is_err() {
                break;
            }
        }
    });

    let description = periph_name(&peripheral)
        .await
        .unwrap_or_else(|| "NIIMBOT-BLE".into());
    Ok(Box::new(BleTransport {
        peripheral,
        characteristic,
        rx,
        description,
    }))
}
