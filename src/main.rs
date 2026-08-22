//! niimblue-rs — NIIMBOT label printer desktop app.
//!
//! Binary crate: lifecycle wiring only. The implementation lives in the
//! workspace crates:
//!
//! - `niimblue-core` — printer protocol, label rendering, job queue
//! - `niimblue-server` — HTTP API server
//! - `niimblue-ui` — GPUI desktop pages

mod app;

fn main() {
    if std::env::var_os("RUST_LOG").is_none() {
        // Safe: called before any other thread runs.
        unsafe { std::env::set_var("RUST_LOG", "info") };
    }
    let _ = env_logger::try_init();

    let app = match app::App::boot() {
        Ok(app) => app,
        Err(err) => {
            eprintln!("failed to start: {err}");
            std::process::exit(1);
        }
    };
    if let Err(err) = app.run() {
        eprintln!("application exited with error: {err}");
        std::process::exit(1);
    }
}
