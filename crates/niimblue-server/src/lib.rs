//! HTTP API server (axum).
//!
//! Exposes the print functionality to other devices on the network:
//!
//! - `GET  /api/info` — connected device status
//! - `GET  /api/config` — supported paper sizes (protocol knowledge)
//! - `POST /api/print` — queue a print job (request carries the label geometry)
//! - `GET  /api/jobs` — all jobs (newest first)
//! - `GET  /api/jobs/{id}` — job status
//! - `POST /api/jobs/{id}/cancel` — cancel a queued/printing job
//!
//! The server is **config-free**: it never reads the application config.
//! Bind host/port are passed by the caller (the UI or the app startup), and
//! every print request must specify the label geometry it wants (paper
//! width/height, direction, dots per mm). The UI owns the config write path.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use parking_lot::RwLock;
use serde_json::{Value, json};
use tokio::runtime::Handle;
use tokio::sync::watch;

use niimblue_core::error::{Error, Result};
use niimblue_core::image::LabelSpec;
use niimblue_core::jobs::PrintRequest;
use niimblue_core::model::PrintParams;
use niimblue_core::printer::PrinterHandle;

/// Everything the HTTP server needs — the shared application config is
/// deliberately not part of this.
#[derive(Clone)]
pub struct ServerState {
    pub printer: PrinterHandle,
    pub jobs: niimblue_core::jobs::JobQueue,
    /// Handle to the app's tokio runtime (the serve task is spawned on it).
    pub runtime: Handle,
}

impl ServerState {
    pub fn new(
        printer: PrinterHandle,
        jobs: niimblue_core::jobs::JobQueue,
        runtime: Handle,
    ) -> Self {
        Self {
            printer,
            jobs,
            runtime,
        }
    }
}

/// The HTTP server handle (start/stop, address, running state).
#[derive(Clone)]
pub struct HttpServer {
    state: ServerState,
    running: Arc<std::sync::atomic::AtomicBool>,
    addr: Arc<RwLock<Option<SocketAddr>>>,
    shutdown_tx: watch::Sender<bool>,
}

impl HttpServer {
    pub fn new(state: ServerState) -> Self {
        let (shutdown_tx, _rx) = watch::channel(false);
        Self {
            state,
            running: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            addr: Arc::new(RwLock::new(None)),
            shutdown_tx,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn addr(&self) -> Option<SocketAddr> {
        *self.addr.read()
    }

    /// List of reasonable listen addresses to display in the UI.
    pub fn display_urls(&self) -> Vec<String> {
        let Some(addr) = self.addr() else {
            return Vec::new();
        };
        let mut candidates = vec![format!("http://127.0.0.1:{}", addr.port())];
        if let Ok(iter) = std::net::UdpSocket::bind("0.0.0.0:0")
            && let Ok(local) = iter.local_addr()
        {
            drop(iter);
            let ip = local.ip();
            if !ip.is_loopback() {
                candidates.push(format!("http://{ip}:{}", addr.port()));
            }
        }
        // Also bind to find the first non-loopback IP via UDP connect trick.
        if let Ok(sock) = std::net::UdpSocket::bind("0.0.0.0:0") {
            let _ = sock.connect("8.8.8.8:80");
            if let Ok(local) = sock.local_addr() {
                let ip = local.ip();
                if !ip.is_loopback() && !candidates.iter().any(|c| c.contains(&ip.to_string())) {
                    candidates.push(format!("http://{ip}:{}", addr.port()));
                }
            }
        }
        candidates
    }

    /// Bind the listener on the given host/port and spawn the axum task on the
    /// app runtime. Host/port come from the caller (the UI), not from config.
    pub fn start(&self, host: &str, port: u16) -> Result<()> {
        if self.is_running() {
            return Ok(());
        }

        let listener = std::net::TcpListener::bind((host, port))
            .map_err(|e| Error::Server(format!("bind {host}:{port} failed: {e}")))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| Error::Server(format!("nonblocking failed: {e}")))?;
        let local_addr = listener
            .local_addr()
            .map_err(|e| Error::Server(format!("local_addr failed: {e}")))?;
        let listener = tokio::net::TcpListener::from_std(listener)
            .map_err(|e| Error::Server(format!("tcp listener failed: {e}")))?;

        let router = router(self.state.clone());
        let mut shutdown_rx = self.shutdown_tx.subscribe();
        let running = self.running.clone();
        let addr = self.addr.clone();

        self.state.runtime.spawn(async move {
            let server = axum::serve(listener, router).with_graceful_shutdown(async move {
                let _ = shutdown_rx.changed().await;
            });
            if server.await.is_ok() {
                log::info!("HTTP server stopped");
            } else {
                log::warn!("HTTP server task ended unexpectedly");
            }
            running.store(false, std::sync::atomic::Ordering::SeqCst);
            *addr.write() = None;
        });

        self.running
            .store(true, std::sync::atomic::Ordering::SeqCst);
        *self.addr.write() = Some(local_addr);
        log::info!("HTTP server listening on {local_addr:?}");
        Ok(())
    }

    pub fn stop(&self) {
        let _ = self.shutdown_tx.send(true);
        // Poll briefly so the UI reflects the transition promptly.
        for _ in 0..10 {
            if !self.is_running() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

fn router(state: ServerState) -> Router {
    Router::new()
        .route(
            "/",
            get(|| async { "niimblue-rs HTTP server (see /api/info)" }),
        )
        .route("/api/info", get(api_info))
        .route("/api/config", get(api_config))
        .route("/api/print", post(api_print))
        .route("/api/jobs", get(api_jobs))
        .route("/api/jobs/{id}", get(api_job))
        .route("/api/jobs/{id}/cancel", post(api_job_cancel))
        .layer(tower_http::cors::CorsLayer::permissive())
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .with_state(state)
}

/// Connected device snapshot.
async fn api_info(State(state): State<ServerState>) -> ApiResult {
    let device = state.printer.status();
    Ok(Json(json!({
        "device": {
            "name": device.name.unwrap_or_default(),
            "model": device.info.model,
            "status": device.state,
            "transport": device.transport,
            "battery": device.heartbeat.charge_level,
            "model_id": device.info.model_id,
        }
    })))
}

/// Supported paper sizes (protocol presets, not the app config).
async fn api_config(State(_state): State<ServerState>) -> ApiResult {
    Ok(Json(json!({
        "paper_sizes": niimblue_core::model::DEFAULT_PAPER_SIZES.iter().map(|p| json!({
            "width": p.width_mm,
            "height": p.height_mm,
            "direction": p.direction,
        })).collect::<Vec<_>>(),
    })))
}

#[derive(serde::Deserialize)]
struct PrintRequestJson {
    content: niimblue_core::image::Content,
    #[serde(default)]
    params: PrintParams,
    /// Label geometry; the server keeps no app config, so every request
    /// carries the paper size it wants.
    label: LabelSpec,
}

/// POST /api/print — queue a job and return its id.
///
/// ```json
/// {"content": {"type":"text","text":"hello","size_mm":4.0},
///  "params": {"density":3,"speed":1,"quantity":1},
///  "label": {"width_mm":50.0,"height_mm":30.0,"direction":"left","dpmm":8.0}}
/// ```
async fn api_print(
    State(state): State<ServerState>,
    Json(body): Json<PrintRequestJson>,
) -> ApiResult {
    let request = PrintRequest {
        content: body.content,
        params: body.params,
        spec: body.label,
    };
    let job_id = state
        .jobs
        .enqueue(request)
        .await
        .map_err(|e| Error::Printer(e.to_string()))?;
    Ok(Json(json!({ "job_id": job_id, "status": "queued" })))
}

async fn api_jobs(State(state): State<ServerState>) -> ApiResult {
    Ok(Json(json!(state.jobs.list())))
}

async fn api_job(State(state): State<ServerState>, Path(id): Path<String>) -> ApiResult {
    match state.jobs.get(&id) {
        Some(job) => Ok(Json(json!(job.snapshot()))),
        None => Err(ApiError::new(
            StatusCode::NOT_FOUND,
            format!("job {id} not found"),
        )),
    }
}

async fn api_job_cancel(State(state): State<ServerState>, Path(id): Path<String>) -> ApiResult {
    state.jobs.cancel(&id);
    Ok(Json(json!({ "job_id": id, "status": "cancelled" })))
}

/// Result type for handlers: JSON on success, error JSON with status code.
pub type ApiResult = std::result::Result<Json<Value>, ApiError>;

pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

impl From<Error> for ApiError {
    fn from(err: Error) -> Self {
        Self::new(StatusCode::BAD_REQUEST, err.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (
            self.status,
            Json(json!({
                "error": self.message,
                "status": self.status.as_u16(),
            })),
        )
            .into_response()
    }
}
