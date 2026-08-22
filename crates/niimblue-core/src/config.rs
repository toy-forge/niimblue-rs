//! Application configuration.
//!
//! Configuration is stored as TOML. Defaults live in the `Default` impls, and
//! partially-specified files (missing sections/fields) are filled from those
//! defaults at deserialization time. The UI can re-read the file on demand or
//! save changes back.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::{
    error::{Error, Result},
    model::{PrintDirection, PrintParams},
};

/// Default NIIMBOT printers use 203 dpi (~8 dots/mm).
pub const DEFAULT_DPMM: f32 = 8.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    /// Bind address.
    #[serde(default = "default_server_host")]
    pub host: String,
    /// Bind port (0 = ask OS for a free port).
    #[serde(default = "default_server_port")]
    pub port: u16,
    /// Whether the HTTP server starts automatically with the app.
    pub auto_start: bool,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "0.0.0.0".into(),
            port: 8080,
            auto_start: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PrinterConfig {
    /// Paper width in mm.
    #[serde(default = "default_paper_width")]
    pub paper_width_mm: u32,
    /// Paper height in mm.
    #[serde(default = "default_paper_height")]
    pub paper_height_mm: u32,
    /// Print direction used when computing dot coordinates.
    pub print_direction: PrintDirection,
    /// Dots per mm (203 dpi ≈ 8, 300 dpi ≈ 11.81).
    #[serde(default = "default_dpmm")]
    pub dpmm: f32,
    /// Dots per inch shortcut used to compute `dpmm` when 0.
    #[serde(default = "default_dpi")]
    pub dpi: u16,
    /// Print density (model-dependent range).
    #[serde(default = "default_density")]
    pub density: u8,
    /// Print speed class (0 slow, 1 fast).
    #[serde(default = "default_speed")]
    pub speed: u8,
}

impl Default for PrinterConfig {
    fn default() -> Self {
        Self {
            paper_width_mm: 50,
            paper_height_mm: 30,
            print_direction: PrintDirection::Left,
            dpmm: DEFAULT_DPMM,
            dpi: 203,
            density: 3,
            speed: 1,
        }
    }
}

impl PrinterConfig {
    /// Dots per mm used for raster; `dpmm` wins when non-zero, otherwise
    /// computed from `dpi`.
    pub fn effective_dpmm(&self) -> f32 {
        if self.dpmm > 0.0 {
            self.dpmm
        } else if self.dpi > 0 {
            self.dpi as f32 / 25.4
        } else {
            DEFAULT_DPMM
        }
    }
}

fn default_server_host() -> String {
    "0.0.0.0".into()
}

fn default_server_port() -> u16 {
    8080
}

fn default_paper_width() -> u32 {
    50
}

fn default_paper_height() -> u32 {
    30
}

fn default_dpmm() -> f32 {
    DEFAULT_DPMM
}

fn default_dpi() -> u16 {
    203
}

fn default_density() -> u8 {
    3
}

fn default_speed() -> u8 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Config {
    pub server: ServerConfig,
    pub printer: PrinterConfig,
}

impl Config {
    /// Load the config file. When the file does not exist the defaults are
    /// returned (the file is not written automatically).
    pub fn load(path: &std::path::Path) -> Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(e) => return Err(e.into()),
        };
        // Missing sections/fields are filled from `Default`/[serde(default)].
        let mut cfg: Config = toml::from_str(&text).map_err(Error::Toml)?;
        cfg.printer.density = cfg.printer.density.max(1);
        Ok(cfg)
    }

    /// Serialize the config to a TOML string.
    pub fn to_toml_string(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    /// Canonical app config directory (platform conventions).
    pub fn default_config_dir() -> PathBuf {
        #[cfg(target_os = "macos")]
        {
            let dir = std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join("Library/Application Support/niimblue-rs"));
            dir.unwrap_or_else(|| PathBuf::from("./niimblue-rs-config"))
        }
        #[cfg(target_os = "windows")]
        {
            let dir = std::env::var_os("APPDATA").map(PathBuf::from);
            dir.unwrap_or_else(|| PathBuf::from("."))
                .join("niimblue-rs")
        }
        #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
        {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(".").join(".config"))
                .join("niimblue-rs")
        }
    }

    pub fn default_config_path() -> PathBuf {
        Self::default_config_dir().join("config.toml")
    }

    /// Best-effort save: returns the path written or the error as string.
    pub fn save(&self, path: &std::path::Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.to_toml_string())?;
        Ok(())
    }
}

impl From<&PrinterConfig> for PrintParams {
    fn from(cfg: &PrinterConfig) -> Self {
        PrintParams {
            density: cfg.density,
            speed: cfg.speed,
            quantity: 1,
            post_process: crate::model::PostProcess::Threshold,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_parses() {
        let toml = Config::default().to_toml_string();
        let parsed: Config = toml::from_str(&toml).unwrap();
        assert_eq!(parsed.server.port, 8080);
        assert_eq!(parsed.printer.paper_width_mm, 50);
    }

    #[test]
    fn partial_config_merges_with_defaults() {
        let text = "[server]\nport = 9000\n";
        std::fs::write(std::env::temp_dir().join("niimblue-test-cfg.toml"), text).unwrap();
        let cfg = Config::load(&std::env::temp_dir().join("niimblue-test-cfg.toml")).unwrap();
        assert_eq!(cfg.server.port, 9000);
        assert_eq!(cfg.server.host, "0.0.0.0"); // from defaults
        assert_eq!(cfg.printer.paper_width_mm, 50); // from defaults
    }

    #[test]
    fn effective_dpmm_derives_from_dpi() {
        let cfg = PrinterConfig {
            dpmm: 0.0,
            dpi: 300,
            ..Default::default()
        };
        let v = cfg.effective_dpmm();
        assert!((v - 11.81).abs() < 0.05, "dpmm was {v}");
    }
}
