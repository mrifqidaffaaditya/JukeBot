use std::time::{Duration, Instant};

use crate::config::ServerAuthConfig;

/// Wraps a formatted chat command that contains a secret password.
/// Its `Debug` implementation always redacts the content to prevent secret leakage in logs.
#[derive(Clone, PartialEq, Eq)]
pub struct SensitiveCommand(String);

impl SensitiveCommand {
    pub fn new(command: String) -> Self {
        Self(command)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SensitiveCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted-auth-command>")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthPluginKind {
    Login,
    Register,
}

impl AuthPluginKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Login => "login",
            Self::Register => "register",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthPluginStatus {
    Disabled,
    Pending,
    Authenticated,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthPluginAction {
    None,
    SendCommand {
        kind: AuthPluginKind,
        command: SensitiveCommand,
        delay: Duration,
    },
    Authenticated,
    Failed(&'static str),
}

pub struct AuthPluginHandler {
    config: ServerAuthConfig,
    password: Option<String>,
    status: AuthPluginStatus,
    attempts: u32,
    last_kind: Option<AuthPluginKind>,
    last_sent_at: Option<Instant>,
}

impl AuthPluginHandler {
    pub fn new(config: ServerAuthConfig) -> Self {
        let password = if config.enabled {
            resolve_password(&config)
        } else {
            None
        };
        let status = if config.enabled {
            AuthPluginStatus::Pending
        } else {
            AuthPluginStatus::Disabled
        };
        Self {
            config,
            password,
            status,
            attempts: 0,
            last_kind: None,
            last_sent_at: None,
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    pub fn has_password(&self) -> bool {
        self.password.as_deref().is_some_and(|p| !p.is_empty())
    }

    pub fn status(&self) -> AuthPluginStatus {
        self.status
    }

    pub fn attempts(&self) -> u32 {
        self.attempts
    }

    pub fn is_authenticated(&self) -> bool {
        matches!(
            self.status,
            AuthPluginStatus::Disabled | AuthPluginStatus::Authenticated
        )
    }

    /// Resets per-connection auth state on spawn/reconnect and optionally triggers `send_on_spawn`.
    pub fn on_spawn(&mut self, now: Instant) -> AuthPluginAction {
        if !self.config.enabled {
            self.status = AuthPluginStatus::Disabled;
            return AuthPluginAction::None;
        }
        self.status = AuthPluginStatus::Pending;
        self.attempts = 0;
        self.last_kind = None;
        self.last_sent_at = None;

        if !self.config.send_on_spawn {
            return AuthPluginAction::None;
        }
        self.prepare_command(AuthPluginKind::Login, now)
    }

    /// Inspects a chat message and emits a login/register action only when:
    /// - `auth_plugin` is enabled and `auto_respond = true`
    /// - `is_system_message == true` (ignores player chat/whispers to prevent prompt spoofing)
    /// - current status is still `Pending`
    pub fn on_chat_message(
        &mut self,
        message: &str,
        is_system_message: bool,
        now: Instant,
    ) -> AuthPluginAction {
        if !self.config.enabled || !self.config.auto_respond || !is_system_message {
            return AuthPluginAction::None;
        }
        if self.status != AuthPluginStatus::Pending {
            return AuthPluginAction::None;
        }

        let lower = message.to_ascii_lowercase();

        if matches_any(&lower, &self.config.success_triggers) {
            self.status = AuthPluginStatus::Authenticated;
            return AuthPluginAction::Authenticated;
        }

        if matches_any(&lower, &self.config.failure_triggers)
            && self.attempts >= self.config.max_attempts
        {
            self.status = AuthPluginStatus::Failed;
            return AuthPluginAction::Failed("batas percobaan auth tercapai setelah gagal");
        }

        // Check register triggers before login triggers so register prompts are never misclassified.
        if matches_any(&lower, &self.config.register_triggers) {
            return self.prepare_command(AuthPluginKind::Register, now);
        }

        if matches_any(&lower, &self.config.login_triggers) {
            return self.prepare_command(AuthPluginKind::Login, now);
        }

        AuthPluginAction::None
    }

    fn prepare_command(&mut self, kind: AuthPluginKind, now: Instant) -> AuthPluginAction {
        let Some(password) = self.password.as_deref() else {
            self.status = AuthPluginStatus::Failed;
            return AuthPluginAction::Failed("password auth_plugin tidak tersedia");
        };
        if password.is_empty() {
            self.status = AuthPluginStatus::Failed;
            return AuthPluginAction::Failed("password auth_plugin kosong");
        }
        if self.attempts >= self.config.max_attempts {
            self.status = AuthPluginStatus::Failed;
            return AuthPluginAction::Failed("batas maksimum percobaan auth tercapai");
        }
        if self.last_kind == Some(kind)
            && let Some(prev) = self.last_sent_at
            && now.duration_since(prev) < Duration::from_millis(self.config.cooldown_ms)
        {
            return AuthPluginAction::None;
        }

        let template = match kind {
            AuthPluginKind::Login => &self.config.login_command,
            AuthPluginKind::Register => &self.config.register_command,
        };
        let formatted = template.replace("{password}", password);
        self.attempts = self.attempts.saturating_add(1);
        self.last_kind = Some(kind);
        self.last_sent_at = Some(now);

        AuthPluginAction::SendCommand {
            kind,
            command: SensitiveCommand::new(formatted),
            delay: Duration::from_millis(self.config.delay_ms),
        }
    }
}

fn resolve_password(config: &ServerAuthConfig) -> Option<String> {
    if let Some(env_name) = config.password_env.as_deref() {
        let trimmed = env_name.trim();
        if !trimmed.is_empty()
            && let Ok(val) = std::env::var(trimmed)
            && !val.is_empty()
        {
            return Some(val);
        }
    }
    config
        .password
        .as_deref()
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
}

fn matches_any(haystack_lower: &str, needles: &[String]) -> bool {
    needles.iter().any(|needle| {
        let n = needle.trim().to_ascii_lowercase();
        !n.is_empty() && haystack_lower.contains(&n)
    })
}
