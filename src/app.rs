//! App lifecycle: config load, tokio runtime, printer core, job queue, HTTP
//! server and the GPUI entry point.
//!
//! This is the composition root of the binary — everything deeper lives in the
//! `niimblue-core` / `niimblue-server` / `niimblue-ui` crates.

use std::path::PathBuf;
use std::sync::Arc;

use gpui::AppContext;
use parking_lot::RwLock;
use tokio::runtime;

use niimblue_core::config::Config;
use niimblue_core::error::{Error, Result};
use niimblue_core::jobs::JobQueue;
use niimblue_core::model::DeviceStatus;
use niimblue_core::printer;
use niimblue_core::state::AppState;
use niimblue_server::{HttpServer, ServerState};

/// The running application.
pub struct App {
    pub state: AppState,
    pub server: HttpServer,
    pub runtime: runtime::Runtime,
    pub config_path: PathBuf,
}

impl App {
    /// Boot everything: config file, tokio runtime, printer core, job queue,
    /// HTTP server (iff configured).
    pub fn boot() -> Result<App> {
        let config_path = Config::default_config_path();
        // Materialize a default config file so users can find/edit it.
        if !config_path.exists()
            && let Err(e) = Config::default().save(&config_path)
        {
            log::info!("could not write default config: {e}");
        }
        let config = Config::load(&config_path)?;
        log::info!("config loaded from {}", config_path.display());

        let runtime = runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(4)
            .thread_name("niimblue-rs")
            .build()
            .map_err(|e| Error::Internal(format!("tokio runtime: {e}")))?;
        // We are on the main thread, not inside the runtime: grab its handle
        // instead of `Handle::current()` (which panics outside a runtime).
        let handle = runtime.handle().clone();

        let printer = printer::spawn_printer_core(&handle, DeviceStatus::default());
        let jobs = JobQueue::spawn(&handle, printer.clone(), printer.shared_status());

        let state = AppState {
            config: Arc::new(RwLock::new(config.clone())),
            printer: printer.clone(),
            jobs: jobs.clone(),
            runtime: handle.clone(),
        };
        // The server deliberately does not read the config: bind host/port
        // come from the caller (here: the config file, read by the binary),
        // and the UI passes its own values when starting it from the Server
        // tab.
        let server = HttpServer::new(ServerState {
            printer: printer.clone(),
            jobs,
            runtime: handle,
        });

        if config.server.auto_start {
            log::info!("auto-starting HTTP server");
            if let Err(e) = server.start(&config.server.host, config.server.port) {
                log::warn!("HTTP server auto-start failed: {e}");
            }
        }

        Ok(App {
            state,
            server,
            runtime,
            config_path,
        })
    }

    /// Run the GPUI desktop app. Blocks on the main thread until quit.
    pub fn run(self) -> anyhow::Result<()> {
        // Keep the tokio runtime alive for the whole session: it hosts the
        // printer core, the job worker and the HTTP server task. It is
        // dropped only after the GPUI app exits.
        let _runtime = self.runtime;
        let state = Arc::new(self.state.clone());
        let server = self.server.clone();
        let config_path = self.config_path.clone();
        gpui::Application::new()
            .with_assets(gpui_component_assets::Assets)
            .run(move |cx| {
                gpui_component::init(cx);
                cx.spawn(async move |cx| {
                    cx.open_window(
                        gpui::WindowOptions {
                            titlebar: Some(gpui_component::TitleBar::title_bar_options()),
                            window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds {
                                origin: gpui::Point::new(gpui::px(40.0), gpui::px(40.0)),
                                size: gpui::Size::new(gpui::px(1160.0), gpui::px(760.0)),
                            })),
                            ..Default::default()
                        },
                        |window, cx| {
                            let view = cx.new(|cx| {
                                niimblue_ui::Home::new(
                                    state.clone(),
                                    server.clone(),
                                    config_path.clone(),
                                    window,
                                    cx,
                                )
                            });
                            cx.new(|cx| gpui_component::Root::new(view, window, cx))
                        },
                    )?;
                    Ok::<_, anyhow::Error>(())
                })
                .detach();
            });
        Ok(())
    }
}
