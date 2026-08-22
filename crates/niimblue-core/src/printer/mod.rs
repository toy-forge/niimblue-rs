//! NIIMBOT printer protocol and device communication.
//!
//! Layering:
//!
//! - [`packet`] — frames, command ids, checksum
//! - [`transport`] — raw byte pipes (BLE / serial / mock)
//! - [`model_meta`] — model table (heads, densities, task selection)
//! - [`task`] — print task variants (pure packet construction)
//! - [`core`] — async printer loop, heartbeat, print driver, [`core::PrinterHandle`]

pub mod core;
pub mod model_meta;
pub mod packet;
pub mod task;
pub mod transport;

pub use core::{PrinterHandle, spawn as spawn_printer_core};
