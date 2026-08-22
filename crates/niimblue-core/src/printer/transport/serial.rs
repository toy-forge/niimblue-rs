//! USB serial transport (NIIMBOT printers expose a USB CDC port on some
//! models; also used for firmware debugging).

use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serialport::SerialPort;

use crate::error::{Error, Result};

use super::Transport;

/// Default baud rate used by NIIMBOT serial devices.
pub const DEFAULT_BAUD: u32 = 115_200;

pub fn list_ports() -> Vec<String> {
    serialport::available_ports()
        .map(|ports| ports.into_iter().map(|p| p.port_name).collect::<Vec<_>>())
        .unwrap_or_default()
}

struct Channel {
    rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    port: Arc<Mutex<Box<dyn SerialPort + Send>>>,
    description: String,
}

#[async_trait::async_trait]
impl Transport for Channel {
    fn description(&self) -> String {
        self.description.clone()
    }

    async fn write(&mut self, data: &[u8]) -> Result<()> {
        tokio::task::spawn_blocking({
            let port = self.port.clone();
            let data = data.to_vec();
            move || -> Result<()> {
                let mut port = port.lock();
                port.write_all(&data)?;
                port.flush()?;
                Ok(())
            }
        })
        .await
        .map_err(|e| Error::Transport(format!("serial write task: {e}")))?
    }

    async fn read(&mut self) -> Result<Vec<u8>> {
        match self.rx.recv().await {
            Some(chunk) => Ok(chunk),
            None => Err(Error::Transport("serial reader stopped".into())),
        }
    }

    async fn close(&mut self) {
        // Drop the boxed port via the lock; a final write is not needed.
        if let Some(_guard) = self.rx.is_closed().then_some(()) {
            self.port.lock().clear(serialport::ClearBuffer::All).ok();
        }
    }
}

pub async fn open(port_name: &str, baud_rate: u32) -> Result<Box<dyn Transport>> {
    let mut port = serialport::new(port_name, baud_rate)
        .timeout(Duration::from_millis(200))
        .open()
        .map_err(|e| Error::Transport(format!("serial open {port_name}: {e}")))?;
    port.set_timeout(Duration::from_millis(200))
        .map_err(|e| Error::Transport(format!("serial timeout: {e}")))?;
    port.set_flow_control(serialport::FlowControl::None)
        .map_err(|e| Error::Transport(format!("serial flow control: {e}")))?;

    // `serialport::new(...).open()` returns `Box<dyn SerialPort>` behind the
    // trait without `+ Send`; the channel wrapper needs it to cross threads.
    let port: Box<dyn SerialPort + Send> = port;
    let port = Arc::new(Mutex::new(port));
    let (tx, rx) = tokio::sync::mpsc::channel(64);

    // Reader thread: block on read and forward chunks to the async channel.
    let reader_port = port.clone();
    tokio::task::spawn_blocking(move || {
        let mut buffer = [0u8; 4096];
        loop {
            let read = {
                let mut p = reader_port.lock();
                p.read(&mut buffer)
            };
            match read {
                Ok(n) if n > 0 => {
                    if tx.blocking_send(buffer[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Ok(_) => {
                    // Timeout with no data — keep polling.
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(_) => break,
            }
        }
    });

    Ok(Box::new(Channel {
        rx,
        port,
        description: format!("serial:{port_name}"),
    }))
}
