//! niimblue-core — the NIIMBOT domain layer.
//!
//! No UI and no HTTP here. Everything needed to talk to a printer:
//!
//! - `error` — unified error type
//! - `model` — data model (device state, jobs, print params)
//! - `config` — TOML configuration with defaults
//! - `printer` — NIIMBOT protocol, task drivers, transports
//! - `image` — content → canvas → dither → encoded rows
//! - `jobs` — serial print queue
//! - `state` — shared `AppState` used by the server and the UI

pub mod config;
pub mod error;
pub mod image;
pub mod jobs;
pub mod model;
pub mod printer;
pub mod state;
