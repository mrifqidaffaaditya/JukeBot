use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldPos {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

/// Pure, fail-closed 3D Euclidean proximity check.
///
/// Returns `true` only if:
/// - `max_distance` is finite and strictly positive
/// - `bot_dim == sender_dim`
/// - all coordinates are finite (rejects `NaN`, `Inf`, `-Inf`)
/// - squared distance is finite and `<= max_distance * max_distance`
pub fn is_within_range(
    bot_dim: &str,
    bot_pos: WorldPos,
    sender_dim: &str,
    sender_pos: WorldPos,
    max_distance: f64,
) -> bool {
    if !max_distance.is_finite() || max_distance <= 0.0 {
        return false;
    }
    if bot_dim != sender_dim {
        return false;
    }
    let coords = [
        bot_pos.x,
        bot_pos.y,
        bot_pos.z,
        sender_pos.x,
        sender_pos.y,
        sender_pos.z,
    ];
    if !coords.iter().all(|c| c.is_finite()) {
        return false;
    }
    let dx = sender_pos.x - bot_pos.x;
    let dy = sender_pos.y - bot_pos.y;
    let dz = sender_pos.z - bot_pos.z;
    let dist_sq = dx * dx + dy * dy + dz * dz;
    dist_sq.is_finite() && dist_sq <= max_distance * max_distance
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GateDecision {
    Allowed,
    DeniedUnauthorized,
    DeniedUnsafeOffline,
    DeniedOutOfRange,
    DeniedLocationUnavailable,
    DeniedRateLimited,
}

impl GateDecision {
    pub fn is_allowed(self) -> bool {
        matches!(self, Self::Allowed)
    }
}

pub struct CommandGateInput<'a> {
    pub sender_uuid: Uuid,
    pub command_name: &'a str,
    pub is_music_command: bool,
    pub is_unsafe_offline_command: bool,
    pub bot_dim: Option<&'a str>,
    pub bot_pos: Option<WorldPos>,
    pub sender_dim: Option<&'a str>,
    pub sender_pos: Option<WorldPos>,
}

pub struct PermissionChecker {
    owners: HashSet<Uuid>,
    owner_global_commands: HashSet<String>,
    enforce_command_distance: bool,
    command_max_distance: f64,
    allow_nearby_music_commands: bool,
    allow_unsafe_offline_commands: bool,
    offline_mode: bool,
    rate_limit_interval: Duration,
    last_command_at: HashMap<Uuid, Instant>,
}

impl PermissionChecker {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        owners: HashSet<Uuid>,
        owner_global_commands: HashSet<String>,
        enforce_command_distance: bool,
        command_max_distance: f64,
        allow_nearby_music_commands: bool,
        allow_unsafe_offline_commands: bool,
        offline_mode: bool,
    ) -> Self {
        Self {
            owners,
            owner_global_commands,
            enforce_command_distance,
            command_max_distance,
            allow_nearby_music_commands,
            allow_unsafe_offline_commands,
            offline_mode,
            rate_limit_interval: Duration::from_millis(750),
            last_command_at: HashMap::new(),
        }
    }

    pub fn with_rate_limit(mut self, interval: Duration) -> Self {
        self.rate_limit_interval = interval;
        self
    }

    /// Evaluates authorization, offline safety, fail-closed proximity gate, and rate limit.
    ///
    /// Order:
    /// 1. Owner UUID allowlist (or `allow_nearby_music_commands` strictly for music commands)
    /// 2. Proximity command gate (skipped only when `enforce_command_distance == false`
    ///    or command is explicitly in `owner_global_commands` for an `owner`)
    /// 3. Offline unsafe command restriction (`!come`, `!follow`, `!goto`, `!halt`, `!say`)
    /// 4. Per-UUID rate limit
    pub fn check(&mut self, input: CommandGateInput<'_>) -> GateDecision {
        self.check_at(input, Instant::now())
    }

    pub fn check_at(&mut self, input: CommandGateInput<'_>, now: Instant) -> GateDecision {
        let is_owner = self.owners.contains(&input.sender_uuid);
        let cmd_lower = input.command_name.to_ascii_lowercase();

        // 1. Authorization check.
        if !is_owner && !(self.allow_nearby_music_commands && input.is_music_command) {
            return GateDecision::DeniedUnauthorized;
        }

        // 2. Proximity command gate (fail-closed).
        let bypass_distance_for_owner =
            is_owner && self.owner_global_commands.contains(cmd_lower.as_str());

        if self.enforce_command_distance && !bypass_distance_for_owner {
            let (Some(bot_dim), Some(bot_pos), Some(sender_dim), Some(sender_pos)) = (
                input.bot_dim,
                input.bot_pos,
                input.sender_dim,
                input.sender_pos,
            ) else {
                return GateDecision::DeniedLocationUnavailable;
            };

            if !is_within_range(
                bot_dim,
                bot_pos,
                sender_dim,
                sender_pos,
                self.command_max_distance,
            ) {
                return GateDecision::DeniedOutOfRange;
            }
        }

        // 3. Offline safety check.
        if self.offline_mode
            && input.is_unsafe_offline_command
            && !self.allow_unsafe_offline_commands
        {
            return GateDecision::DeniedUnsafeOffline;
        }

        // 4. Per-UUID rate limit.
        if let Some(prev) = self.last_command_at.get(&input.sender_uuid)
            && now.duration_since(*prev) < self.rate_limit_interval
        {
            return GateDecision::DeniedRateLimited;
        }
        self.last_command_at.insert(input.sender_uuid, now);

        GateDecision::Allowed
    }
}
