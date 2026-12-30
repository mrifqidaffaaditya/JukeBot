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
    /// Opt-in fallback for servers whose /msg plugin formats whispers as SystemChat
    /// (without sender_uuid). Default false (strict UUID-only authorization per PRD §6).
    #[serde(default)]
    pub allow_plugin_whisper_fallback: bool,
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
    #[serde(default)]
    pub auth_plugin: ServerAuthConfig,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ServerAuthConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub password_env: Option<String>,
    #[serde(default = "default_login_command")]
    pub login_command: String,
    #[serde(default = "default_register_command")]
    pub register_command: String,
    #[serde(default = "default_true")]
    pub auto_respond: bool,
    #[serde(default)]
    pub send_on_spawn: bool,
    #[serde(default = "default_auth_delay_ms")]
    pub delay_ms: u64,
    #[serde(default = "default_auth_max_attempts")]
    pub max_attempts: u32,
    #[serde(default = "default_auth_cooldown_ms")]
    pub cooldown_ms: u64,
    #[serde(default = "default_login_triggers")]
    pub login_triggers: Vec<String>,
    #[serde(default = "default_register_triggers")]
    pub register_triggers: Vec<String>,
    #[serde(default = "default_success_triggers")]
    pub success_triggers: Vec<String>,
    #[serde(default = "default_failure_triggers")]
    pub failure_triggers: Vec<String>,
}

impl std::fmt::Debug for ServerAuthConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerAuthConfig")
            .field("enabled", &self.enabled)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("password_env", &self.password_env)
            .field("login_command", &self.login_command)
            .field("register_command", &self.register_command)
            .field("auto_respond", &self.auto_respond)
            .field("send_on_spawn", &self.send_on_spawn)
            .field("delay_ms", &self.delay_ms)
            .field("max_attempts", &self.max_attempts)
            .field("cooldown_ms", &self.cooldown_ms)
            .finish()
    }
}

impl Default for ServerAuthConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            password: None,
            password_env: None,
            login_command: default_login_command(),
            register_command: default_register_command(),
            auto_respond: true,
            send_on_spawn: false,
            delay_ms: default_auth_delay_ms(),
            max_attempts: default_auth_max_attempts(),
            cooldown_ms: default_auth_cooldown_ms(),
            login_triggers: default_login_triggers(),
            register_triggers: default_register_triggers(),
            success_triggers: default_success_triggers(),
            failure_triggers: default_failure_triggers(),
        }
    }
}

fn default_login_command() -> String {
    "/login {password}".to_owned()
}

fn default_register_command() -> String {
    "/register {password} {password}".to_owned()
}

fn default_auth_delay_ms() -> u64 {
    1500
}

fn default_auth_max_attempts() -> u32 {
    3
}

fn default_auth_cooldown_ms() -> u64 {
    5000
}

fn default_login_triggers() -> Vec<String> {
    [
        "/login",
        "/l ",
        "please login",
        "use /login",
        "login with",
        "silakan login",
        "silahkan login",
        "masukkan password",
        "already registered",
        "sudah terdaftar",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn default_register_triggers() -> Vec<String> {
    [
        "/register",
        "/reg ",
        "please register",
        "use /register",
        "register with",
        "silakan register",
        "silahkan register",
        "silakan daftar",
        "silahkan daftar",
        "belum terdaftar",
        "not registered",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn default_success_triggers() -> Vec<String> {
    [
        "successfully logged in",
        "successful login",
        "logged in!",
        "successfully registered",
        "berhasil login",
        "login berhasil",
        "berhasil mendaftar",
        "berhasil register",
        "register berhasil",
        "daftar berhasil",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

fn default_failure_triggers() -> Vec<String> {
    [
        "wrong password",
        "incorrect password",
        "invalid password",
        "password salah",
        "passwords don't match",
        "passwords do not match",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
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
            "loop", "join", "leave", "come", "follow", "goto", "halt", "say", "quit",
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
            let ap = &server.auth_plugin;
            if ap.enabled {
                let has_pw = ap.password.as_deref().is_some_and(|p| !p.is_empty());
                let has_env = ap
                    .password_env
                    .as_deref()
                    .is_some_and(|e| !e.trim().is_empty());
                if !has_pw && !has_env {
                    return Err(ConfigError::Validation(format!(
                        "`servers.{name}.auth_plugin` aktif tetapi `password` maupun `password_env` belum diisi"
                    )));
                }
                if !ap.login_command.starts_with('/') || !ap.login_command.contains("{password}") {
                    return Err(ConfigError::Validation(format!(
                        "`servers.{name}.auth_plugin.login_command` harus diawali '/' dan mengandung '{{password}}'"
                    )));
                }
                if !ap.register_command.starts_with('/')
                    || !ap.register_command.contains("{password}")
                {
                    return Err(ConfigError::Validation(format!(
                        "`servers.{name}.auth_plugin.register_command` harus diawali '/' dan mengandung '{{password}}'"
                    )));
                }
                if ap.max_attempts == 0 {
                    return Err(ConfigError::Validation(format!(
                        "`servers.{name}.auth_plugin.max_attempts` minimal 1"
                    )));
                }
                if ap.cooldown_ms < 500 {
                    return Err(ConfigError::Validation(format!(
                        "`servers.{name}.auth_plugin.cooldown_ms` minimal 500"
                    )));
                }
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
