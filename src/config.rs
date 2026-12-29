use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use uuid::Uuid;

pub const MAX_COMMAND_DISTANCE_LIMIT: f64 = 256.0;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("gagal membaca file konfigurasi {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("gagal mem-parse TOML konfigurasi: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("konfigurasi tidak valid: {0}")]
    Validation(String),
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AppConfig {
    pub active: String,
    pub music_dir: PathBuf,
    #[serde(default = "default_prefix")]
    pub command_prefix: String,
    #[serde(default)]
    pub owners: Vec<Uuid>,

    #[serde(default)]
    pub allow_public_chat_commands: bool,
    #[serde(default)]
    pub allow_unsafe_offline_commands: bool,
    #[serde(default = "default_true")]
    pub enforce_command_distance: bool,
    #[serde(default = "default_command_max_distance")]
    pub command_max_distance: f64,
    #[serde(default)]
    pub owner_global_commands: Vec<String>,
    #[serde(default)]
    pub allow_nearby_music_commands: bool,

    #[serde(default = "default_volume")]
    pub default_volume: u8,

    pub servers: BTreeMap<String, ServerProfile>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ServerProfile {
    pub address: String,
    pub auth: AuthMode,
    pub username: String,
    #[serde(default = "default_true")]
    pub voice: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthMode {
    Offline,
    Microsoft,
}

fn default_prefix() -> String {
    "!".to_owned()
}

fn default_true() -> bool {
    true
}

fn default_command_max_distance() -> f64 {
    16.0
}

fn default_volume() -> u8 {
    50
}

impl AppConfig {
    pub fn load_from_path(path: &Path) -> Result<Self, ConfigError> {
        let raw = fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        let cfg = Self::from_toml_str(&raw)?;
        Ok(cfg)
    }

    pub fn from_toml_str(raw: &str) -> Result<Self, ConfigError> {
        let cfg: Self = toml::from_str(raw)?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.active.trim().is_empty() {
            return Err(ConfigError::Validation(
                "field `active` tidak boleh kosong".to_owned(),
            ));
        }
        if !self.servers.contains_key(&self.active) {
            return Err(ConfigError::Validation(format!(
                "profil server aktif `{}` tidak ditemukan di [servers]",
                self.active
            )));
        }
        if self.command_prefix.is_empty() || self.command_prefix.chars().any(char::is_whitespace) {
            return Err(ConfigError::Validation(
                "`command_prefix` tidak boleh kosong atau mengandung spasi".to_owned(),
            ));
        }
        if self.command_prefix.starts_with('/') {
            return Err(ConfigError::Validation(
                "`command_prefix` tidak boleh diawali '/'".to_owned(),
            ));
        }
        if !self.command_max_distance.is_finite()
            || self.command_max_distance <= 0.0
            || self.command_max_distance > MAX_COMMAND_DISTANCE_LIMIT
        {
            return Err(ConfigError::Validation(format!(
                "`command_max_distance` harus finite dan di dalam rentang (0.0, {MAX_COMMAND_DISTANCE_LIMIT}]"
            )));
        }
        if self.default_volume > 100 {
            return Err(ConfigError::Validation(
                "`default_volume` harus berada di rentang 0..=100".to_owned(),
            ));
        }
        if self.music_dir.as_os_str().is_empty() {
            return Err(ConfigError::Validation(
                "`music_dir` tidak boleh kosong".to_owned(),
            ));
        }

        // Validate owner_global_commands against known deterministic commands only.
        let allowed_cmd_names: HashSet<&'static str> = [
            "help", "status", "ping", "play", "queue", "skip", "pause", "resume", "stop", "vol",
            "join", "leave", "come", "follow", "goto", "halt", "say", "quit",
        ]
        .into_iter()
        .collect();
        for name in &self.owner_global_commands {
            let normalized = name.trim().to_ascii_lowercase();
            if !allowed_cmd_names.contains(normalized.as_str()) {
                return Err(ConfigError::Validation(format!(
                    "perintah tidak dikenal di `owner_global_commands`: `{name}`"
                )));
            }
        }

        for (name, server) in &self.servers {
            if server.address.trim().is_empty() {
                return Err(ConfigError::Validation(format!(
                    "alamat server `{name}` tidak boleh kosong"
                )));
            }
            if server.username.trim().is_empty() {
                return Err(ConfigError::Validation(format!(
                    "username pada server `{name}` tidak boleh kosong"
                )));
            }
        }

        Ok(())
    }

    pub fn active_server(&self) -> Option<&ServerProfile> {
        self.servers.get(&self.active)
    }

    pub fn owner_set(&self) -> HashSet<Uuid> {
        self.owners.iter().copied().collect()
    }

    pub fn global_command_set(&self) -> HashSet<String> {
        self.owner_global_commands
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .collect()
    }
}
