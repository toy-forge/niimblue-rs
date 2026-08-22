//! Shared, thread-safe application pieces used by the HTTP handlers and the
//! UI. Everything here is cheaply cloneable.

use std::sync::Arc;

use parking_lot::RwLock;
use tokio::runtime::Handle;

use crate::config::Config;
use crate::jobs::JobQueue;
use crate::printer::PrinterHandle;

/// The composition root both the HTTP server and the UI operate on: config,
/// printer handle, job queue and a handle to the app's tokio runtime.
#[derive(Clone)]
pub struct AppState {
    pub config: Arc<RwLock<Config>>,
    pub printer: PrinterHandle,
    pub jobs: JobQueue,
    /// Handle to the app's tokio runtime (used to spawn tasks on it).
    pub runtime: Handle,
}
