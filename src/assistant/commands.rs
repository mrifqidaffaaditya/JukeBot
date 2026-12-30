use crate::audio::player::LoopMode;

/// Deterministic prefix-based commands supported by JukeBot.
///
/// Explicitly NO AI voice chat commands (`!ask`, `!tts`, natural language, etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotParsedCommand {
    Help,
    Status,
    Ping,
    Play(String),
    Queue,
    Skip,
    Pause,
    Resume,
    Stop,
    Vol(u8),
    Loop(Option<LoopMode>),
    Join {
        group: String,
        password: Option<String>,
    },
    Leave,
    Come,
    Follow(String),
    Goto {
        x: i32,
        y: i32,
        z: i32,
    },
    Halt,
    Say(String),
    Quit,
}

impl BotParsedCommand {
    /// Canonical lowercase command name (used by `owner_global_commands`).
    pub fn name(&self) -> &'static str {
        match self {
            Self::Help => "help",
            Self::Status => "status",
            Self::Ping => "ping",
            Self::Play(_) => "play",
            Self::Queue => "queue",
            Self::Skip => "skip",
            Self::Pause => "pause",
            Self::Resume => "resume",
            Self::Stop => "stop",
            Self::Vol(_) => "vol",
            Self::Loop(_) => "loop",
            Self::Join { .. } => "join",
            Self::Leave => "leave",
            Self::Come => "come",
            Self::Follow(_) => "follow",
            Self::Goto { .. } => "goto",
            Self::Halt => "halt",
            Self::Say(_) => "say",
            Self::Quit => "quit",
        }
    }

    /// Whether this command can be delegated to non-owner nearby players when
    /// `allow_nearby_music_commands = true`.
    pub fn is_music_command(&self) -> bool {
        matches!(
            self,
            Self::Play(_)
                | Self::Queue
                | Self::Skip
                | Self::Pause
                | Self::Resume
                | Self::Stop
                | Self::Vol(_)
        )
    }

    /// Movement and public chat commands are disabled by default in offline mode
    /// unless `allow_unsafe_offline_commands = true`.
    pub fn is_unsafe_offline_command(&self) -> bool {
        matches!(
            self,
            Self::Come | Self::Follow(_) | Self::Goto { .. } | Self::Halt | Self::Say(_)
        )
    }
}

/// Attempts to extract `(sender_username, message_body)` from a plugin-formatted
/// incoming whisper delivered as SystemChat (where Minecraft does not include `sender_uuid`).
///
/// Supported formats include:
/// - `✉ [Rank] Daichi_keii → ᴍᴇ • !help`
/// - `Daichi_keii -> me: !help`
/// - `Daichi_keii whispers: !help`
///
/// Only used when `allow_plugin_whisper_fallback = true` (default `false`).
pub fn parse_plugin_whisper(input: &str) -> Option<(String, String)> {
    let trimmed = input.trim();
    for sep in [
        "→ ᴍᴇ •",
        "→ me •",
        "→ ME •",
        "-> me •",
        "-> me:",
        "whispers:",
    ] {
        if let Some((left, right)) = trimmed.split_once(sep) {
            let username = left.split_whitespace().last()?.trim();
            let body = right.trim();
            if !username.is_empty()
                && !body.is_empty()
                && username.len() <= 16
                && username
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                return Some((username.to_owned(), body.to_owned()));
            }
        }
    }
    None
}

/// Parses a chat/whisper message into a deterministic command if it starts with `prefix`.
/// Returns `None` for non-commands, unknown commands (including any AI/LLM/TTS commands),
/// or malformed arguments.
pub fn parse_command(prefix: &str, input: &str) -> Option<BotParsedCommand> {
    if prefix.is_empty() {
        return None;
    }
    let trimmed = input.trim();
    let without_prefix = trimmed.strip_prefix(prefix)?;
    if without_prefix.is_empty() {
        return None;
    }

    let mut parts = without_prefix.split_whitespace();
    let cmd = parts.next()?.to_ascii_lowercase();
    let rest = without_prefix[cmd.len()..].trim();

    match cmd.as_str() {
        "help" if rest.is_empty() => Some(BotParsedCommand::Help),
        "status" if rest.is_empty() => Some(BotParsedCommand::Status),
        "ping" if rest.is_empty() => Some(BotParsedCommand::Ping),
        "queue" if rest.is_empty() => Some(BotParsedCommand::Queue),
        "skip" if rest.is_empty() => Some(BotParsedCommand::Skip),
        "pause" if rest.is_empty() => Some(BotParsedCommand::Pause),
        "resume" if rest.is_empty() => Some(BotParsedCommand::Resume),
        "stop" if rest.is_empty() => Some(BotParsedCommand::Stop),
        "leave" if rest.is_empty() => Some(BotParsedCommand::Leave),
        "come" if rest.is_empty() => Some(BotParsedCommand::Come),
        "halt" if rest.is_empty() => Some(BotParsedCommand::Halt),
        "quit" if rest.is_empty() => Some(BotParsedCommand::Quit),
        "play" if !rest.is_empty() => Some(BotParsedCommand::Play(rest.to_owned())),
        "vol" => {
            let val_str = parts.next()?;
            if parts.next().is_some() {
                return None;
            }
            let vol: u8 = val_str.parse().ok()?;
            if vol > 100 {
                return None;
            }
            Some(BotParsedCommand::Vol(vol))
        }
        "loop" => {
            let mode = match parts.next() {
                None => None,
                Some(arg) => {
                    if parts.next().is_some() {
                        return None;
                    }
                    match arg.to_ascii_lowercase().as_str() {
                        "on" | "track" | "1" => Some(LoopMode::Track),
                        "queue" | "all" => Some(LoopMode::Queue),
                        "off" | "0" => Some(LoopMode::Off),
                        _ => return None,
                    }
                }
            };
            Some(BotParsedCommand::Loop(mode))
        }
        "join" => {
            let group = parts.next()?.to_owned();
            let password = parts.next().map(str::to_owned);
            if parts.next().is_some() {
                return None;
            }
            Some(BotParsedCommand::Join { group, password })
        }
        "follow" => {
            let target = parts.next()?.to_owned();
            if parts.next().is_some() {
                return None;
            }
            Some(BotParsedCommand::Follow(target))
        }
        "goto" => {
            let x: i32 = parts.next()?.parse().ok()?;
            let y: i32 = parts.next()?.parse().ok()?;
            let z: i32 = parts.next()?.parse().ok()?;
            if parts.next().is_some() {
                return None;
            }
            Some(BotParsedCommand::Goto { x, y, z })
        }
        "say" if !rest.is_empty() => {
            // Prevent executing server slash commands via !say.
            if rest.starts_with('/') {
                return None;
            }
            Some(BotParsedCommand::Say(rest.to_owned()))
        }
        _ => None,
    }
}
