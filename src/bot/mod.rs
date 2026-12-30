pub mod auth_plugin;

use std::sync::Arc;
use std::sync::atomic::AtomicU8;
use std::time::Duration;

use anyhow::Result;
use tokio::sync::{RwLock, mpsc, watch};
#[cfg(not(feature = "minecraft"))]
use tracing::{info, warn};
use uuid::Uuid;

use crate::assistant::permission::WorldPos;
use crate::audio::player::AudioCommand;
use crate::config::AppConfig;
use crate::voice::session::{VoiceCommand, VoiceStateSnapshot};

/// Exponential backoff schedule: 5s -> 10s -> 20s -> ... -> capped at 5 minutes (300s).
pub fn reconnect_backoff_duration(attempt: u32) -> Duration {
    const BASE_SECS: u64 = 5;
    const MAX_SECS: u64 = 300;
    let shift = attempt.min(10);
    let secs = BASE_SECS.saturating_mul(1u64 << shift).min(MAX_SECS);
    Duration::from_secs(secs)
}

/// Checks whether a disconnect reason indicates a permanent refusal (ban / whitelist)
/// where reconnecting automatically should stop.
pub fn is_permanent_disconnect_reason(reason: &str) -> bool {
    let lower = reason.to_ascii_lowercase();
    lower.contains("banned")
        || lower.contains("not white-listed")
        || lower.contains("not whitelisted")
        || lower.contains("whitelist")
}

#[derive(Debug, Clone)]
pub enum BotCommand {
    Say(String),
    Whisper { target: String, text: String },
    Come(Uuid),
    Follow(String),
    Goto { x: i32, y: i32, z: i32 },
    Halt,
    SendCustomPayload { channel: String, data: Vec<u8> },
    Quit,
}

#[derive(Debug, Clone, Default)]
pub struct BotStateSnapshot {
    pub connected: bool,
    pub dimension: Option<String>,
    pub position: Option<WorldPos>,
    pub server_has_svc: bool,
}

/// Looks up a player's dimension & position from a snapshot provider.
///
/// With `--features minecraft` enabled, this reads directly from Azalea's verified API:
/// - `client.position() -> AzaleaResult<Vec3>`
/// - `client.world_name() -> AzaleaResult<WorldName>`
/// - `client.entity_by_uuid(uuid) -> Option<EntityRef>`
///   - `entity_ref.position() -> AzaleaResult<Vec3>`
///   - `entity_ref.world_name() -> AzaleaResult<WorldName>`
///
/// If the player is outside entity tracking range, vanished, or in another dimension,
/// `entity_by_uuid` returns `None` and the proximity command gate fails closed.
#[derive(Debug, Clone)]
pub struct EntityLocation {
    pub dimension: String,
    pub pos: WorldPos,
}

#[cfg(feature = "minecraft")]
pub mod azalea_runtime {
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::AtomicU8;

    use anyhow::Result;
    use azalea::pathfinder::PathfinderClientExt;
    use azalea::pathfinder::goals::{BlockPosGoal, RadiusGoal};
    use azalea::prelude::*;
    use azalea::protocol::packets::game::{ClientboundGamePacket, ServerboundCustomPayload};
    use azalea::{BlockPos, Identifier};
    use tokio::sync::{RwLock, mpsc, watch};
    use tracing::{info, warn};
    use uuid::Uuid;

    use std::time::Instant;

    use crate::assistant::actions::{ActionContext, execute_command};
    use crate::assistant::commands::{parse_command, parse_plugin_whisper};
    use crate::assistant::permission::{CommandGateInput, PermissionChecker, WorldPos};
    use crate::audio::player::AudioCommand;
    use crate::bot::auth_plugin::{AuthPluginAction, AuthPluginHandler, AuthPluginStatus};
    use crate::bot::{BotCommand, BotStateSnapshot, EntityLocation, reconnect_backoff_duration};
    use crate::config::{AppConfig, AuthMode};
    use crate::voice::protocol::{
        CH_ADD_GROUP, CH_JOINED_GROUP, CH_REGISTER, CH_REMOVE_GROUP, CH_REQUEST_SECRET, CH_SECRET,
        COMPATIBILITY_VERSION_20, ClientGroup, encode_register_payload,
        encode_request_secret_payload, parse_add_group_payload, parse_joined_group_payload,
        parse_remove_group_payload, parse_secret_payload,
    };
    use crate::voice::session::{VoiceCommand, VoiceStateSnapshot, run_voice_session};

    struct BotHandlerInner {
        config: Arc<AppConfig>,
        permission: Arc<tokio::sync::Mutex<PermissionChecker>>,
        auth_plugin: Arc<tokio::sync::Mutex<AuthPluginHandler>>,
        audio_tx: mpsc::Sender<AudioCommand>,
        voice_tx: mpsc::Sender<VoiceCommand>,
        bot_cmd_tx: mpsc::Sender<BotCommand>,
        volume_percent: Arc<AtomicU8>,
        bot_state: Arc<RwLock<BotStateSnapshot>>,
        voice_state: Arc<RwLock<VoiceStateSnapshot>>,
        groups: Arc<RwLock<HashMap<Uuid, ClientGroup>>>,
        active_client: Arc<RwLock<Option<Client>>>,
        server_host: String,
    }

    #[derive(Clone, Default, Component)]
    struct BotHandlerState(Option<Arc<BotHandlerInner>>);

    pub fn lookup_bot_location(client: &Client) -> Option<EntityLocation> {
        let pos = client.position().ok()?;
        let world = client.world_name().ok()?;
        Some(EntityLocation {
            dimension: world.0.to_string(),
            pos: WorldPos {
                x: pos.x,
                y: pos.y,
                z: pos.z,
            },
        })
    }

    pub fn lookup_player_location(client: &Client, uuid: Uuid) -> Option<EntityLocation> {
        let entity = client.entity_by_uuid(uuid)?;
        let pos = entity.position().ok()?;
        let world = entity.world_name().ok()?;
        Some(EntityLocation {
            dimension: world.0.to_string(),
            pos: WorldPos {
                x: pos.x,
                y: pos.y,
                z: pos.z,
            },
        })
    }

    fn send_custom_payload(client: &Client, channel: &str, data: Vec<u8>) {
        let Ok(identifier) = channel.parse::<Identifier>() else {
            warn!(channel = %channel, "identifier custom payload tidak valid");
            return;
        };
        client.write_packet(ServerboundCustomPayload {
            identifier,
            data: data.into(),
        });
    }

    async fn handle_server_auth_text(state: &BotHandlerInner, bot: &Client, text: &str) -> bool {
        let (is_pending, action) = {
            let mut auth = state.auth_plugin.lock().await;
            let pending = auth.is_enabled() && auth.status() == AuthPluginStatus::Pending;
            let action = auth.on_chat_message(text, true, Instant::now());
            (pending, action)
        };
        if is_pending && !text.trim().is_empty() {
            info!(server_msg = %text, "Pesan server saat auth pending");
        }
        match action {
            AuthPluginAction::SendCommand {
                kind,
                command,
                delay,
            } => {
                let bot_clone = bot.clone();
                info!(
                    kind = kind.as_str(),
                    delay_ms = delay.as_millis(),
                    "Merespons prompt auth server (password disembunyikan)."
                );
                tokio::spawn(async move {
                    tokio::time::sleep(delay).await;
                    bot_clone.chat(command.expose());
                });
                true
            }
            AuthPluginAction::Authenticated => {
                info!("Bot berhasil terautentikasi di plugin auth server.");
                true
            }
            AuthPluginAction::Failed(reason) => {
                warn!(reason = %reason, "Autentikasi plugin server gagal.");
                true
            }
            AuthPluginAction::None => false,
        }
    }

    pub async fn start_azalea_bot(
        config: AppConfig,
        audio_tx: mpsc::Sender<AudioCommand>,
        voice_tx: mpsc::Sender<VoiceCommand>,
        voice_rx: mpsc::Receiver<VoiceCommand>,
        bot_cmd_tx: mpsc::Sender<BotCommand>,
        mut bot_cmd_rx: mpsc::Receiver<BotCommand>,
        volume_percent: Arc<AtomicU8>,
        bot_state: Arc<RwLock<BotStateSnapshot>>,
        voice_state: Arc<RwLock<VoiceStateSnapshot>>,
        mut shutdown_rx: watch::Receiver<bool>,
    ) -> Result<()> {
        let server = config
            .active_server()
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("profil server aktif tidak ditemukan"))?;
        let server_host = server
            .address
            .split(':')
            .next()
            .unwrap_or("127.0.0.1")
            .to_owned();

        let account = match server.auth {
            AuthMode::Offline => Account::offline(&server.username),
            AuthMode::Microsoft => Account::microsoft(&server.username).await?,
        };

        let permission = Arc::new(tokio::sync::Mutex::new(PermissionChecker::new(
            config.owner_set(),
            config.global_command_set(),
            config.enforce_command_distance,
            config.command_max_distance,
            config.allow_nearby_music_commands,
            config.allow_unsafe_offline_commands,
            server.auth == AuthMode::Offline,
        )));

        let auth_plugin = Arc::new(tokio::sync::Mutex::new(AuthPluginHandler::new(
            server.auth_plugin.clone(),
        )));

        let groups = Arc::new(RwLock::new(HashMap::new()));
        let active_client: Arc<RwLock<Option<Client>>> = Arc::new(RwLock::new(None));
        let voice_task = tokio::spawn(run_voice_session(voice_rx, Arc::clone(&voice_state)));

        let cmd_client = Arc::clone(&active_client);
        let cmd_task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    cmd = bot_cmd_rx.recv() => {
                        let Some(cmd) = cmd else { break; };
                        let client_opt = cmd_client.read().await.clone();
                        match cmd {
                            BotCommand::Quit => {
                                info!("Perintah !quit diterima; keluar dengan rapi.");
                                std::process::exit(0);
                            }
                            BotCommand::Say(text) => {
                                if let Some(client) = client_opt {
                                    client.chat(text);
                                }
                            }
                            BotCommand::Whisper { target, text } => {
                                if let Some(client) = client_opt {
                                    client.chat(format!("/msg {target} {text}"));
                                }
                            }
                            BotCommand::Come(uuid) => {
                                if let Some(client) = client_opt
                                    && let Some(loc) = lookup_player_location(&client, uuid)
                                {
                                    let goal = RadiusGoal {
                                        pos: BlockPos::new(
                                            loc.pos.x.floor() as i32,
                                            loc.pos.y.floor() as i32,
                                            loc.pos.z.floor() as i32,
                                        )
                                        .center(),
                                        radius: 2.0,
                                    };
                                    client.start_goto(goal);
                                }
                            }
                            BotCommand::Follow(name) => {
                                if let Some(client) = client_opt
                                    && let Ok(tab_list) = client.tab_list()
                                    && let Some(tab) = tab_list
                                        .values()
                                        .find(|p| p.profile.name.eq_ignore_ascii_case(&name))
                                    && let Some(loc) =
                                        lookup_player_location(&client, tab.profile.uuid)
                                {
                                    let goal = RadiusGoal {
                                        pos: BlockPos::new(
                                            loc.pos.x.floor() as i32,
                                            loc.pos.y.floor() as i32,
                                            loc.pos.z.floor() as i32,
                                        )
                                        .center(),
                                        radius: 2.5,
                                    };
                                    client.start_goto(goal);
                                }
                            }
                            BotCommand::Goto { x, y, z } => {
                                if let Some(client) = client_opt {
                                    client.start_goto(BlockPosGoal(BlockPos::new(x, y, z)));
                                }
                            }
                            BotCommand::Halt => {
                                if let Some(client) = client_opt {
                                    client.stop_pathfinding();
                                }
                            }
                            BotCommand::SendCustomPayload { channel, data } => {
                                if let Some(client) = client_opt {
                                    send_custom_payload(&client, &channel, data);
                                }
                            }
                        }
                    }
                }
            }
        });

        let state = BotHandlerState(Some(Arc::new(BotHandlerInner {
            config: Arc::new(config),
            permission,
            auth_plugin,
            audio_tx,
            voice_tx,
            bot_cmd_tx,
            volume_percent,
            bot_state,
            voice_state,
            groups,
            active_client,
            server_host,
        })));

        let handle_event = move |bot: Client, event: Event, state: BotHandlerState| async move {
            let Some(state) = state.0 else {
                return Ok::<(), anyhow::Error>(());
            };
            match event {
                Event::Spawn => {
                    *state.active_client.write().await = Some(bot.clone());
                    if let Some(loc) = lookup_bot_location(&bot) {
                        let mut st = state.bot_state.write().await;
                        st.connected = true;
                        st.dimension = Some(loc.dimension);
                        st.position = Some(loc.pos);
                    }
                    let spawn_action = state.auth_plugin.lock().await.on_spawn(Instant::now());
                    match spawn_action {
                        AuthPluginAction::SendCommand {
                            kind,
                            command,
                            delay,
                        } => {
                            let bot_clone = bot.clone();
                            info!(
                                kind = kind.as_str(),
                                delay_ms = delay.as_millis(),
                                "Menjadwalkan perintah auth server (password disembunyikan)."
                            );
                            tokio::spawn(async move {
                                tokio::time::sleep(delay).await;
                                bot_clone.chat(command.expose());
                            });
                        }
                        AuthPluginAction::Failed(reason) => {
                            warn!(reason = %reason, "Gagal memulai auth_plugin saat spawn.");
                        }
                        _ => {}
                    }
                    if state
                        .config
                        .active_server()
                        .map(|s| s.voice)
                        .unwrap_or(false)
                    {
                        let reg = encode_register_payload(&[
                            CH_SECRET,
                            CH_ADD_GROUP,
                            CH_REMOVE_GROUP,
                            CH_JOINED_GROUP,
                        ]);
                        send_custom_payload(&bot, CH_REGISTER, reg);
                        let req = encode_request_secret_payload(COMPATIBILITY_VERSION_20);
                        send_custom_payload(&bot, CH_REQUEST_SECRET, req);
                        info!("Mengirim handshake Simple Voice Chat (compat v20).");
                    } else {
                        info!("Fitur voice dinonaktifkan pada profil server aktif.");
                    }
                }
                Event::Packet(packet) => match packet.as_ref() {
                    ClientboundGamePacket::SetTitleText(title) => {
                        let text = title.text.to_string();
                        let _ = handle_server_auth_text(&state, &bot, &text).await;
                    }
                    ClientboundGamePacket::SetSubtitleText(subtitle) => {
                        let text = subtitle.text.to_string();
                        let _ = handle_server_auth_text(&state, &bot, &text).await;
                    }
                    ClientboundGamePacket::CustomPayload(cp) => {
                        let id = cp.identifier.to_string();
                        if id == CH_SECRET {
                            match parse_secret_payload(&cp.data) {
                                Ok(secret) => {
                                    let mut st = state.bot_state.write().await;
                                    st.server_has_svc = true;
                                    drop(st);
                                    info!(
                                        port = secret.server_port,
                                        mtu = secret.mtu_size,
                                        distance = secret.voice_chat_distance,
                                        groups_enabled = secret.groups_enabled,
                                        "Menerima secret SVC (secret disembunyikan dari log)."
                                    );
                                    let _ = state.voice_tx.try_send(VoiceCommand::Connect {
                                        host: if secret.voice_host.is_empty() {
                                            state.server_host.clone()
                                        } else {
                                            secret.voice_host.clone()
                                        },
                                        secret,
                                    });
                                }
                                Err(err) => {
                                    warn!(error = %err, "Gagal mem-parse paket voicechat:secret");
                                }
                            }
                        } else if id == CH_ADD_GROUP {
                            if let Ok(group) = parse_add_group_payload(&cp.data) {
                                state.groups.write().await.insert(group.id, group);
                            }
                        } else if id == CH_REMOVE_GROUP {
                            if let Ok(gid) = parse_remove_group_payload(&cp.data) {
                                state.groups.write().await.remove(&gid);
                            }
                        } else if id == CH_JOINED_GROUP {
                            if let Ok(joined) = parse_joined_group_payload(&cp.data) {
                                let mut vst = state.voice_state.write().await;
                                if joined.wrong_password {
                                    warn!("Gagal masuk grup voice: password salah.");
                                } else {
                                    vst.current_group_id = joined.group_id;
                                    if let Some(gid) = joined.group_id {
                                        if let Some(g) = state.groups.read().await.get(&gid) {
                                            vst.current_group_name = Some(g.name.clone());
                                        }
                                    } else {
                                        vst.current_group_name = None;
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                },
                Event::Chat(chat) => {
                    let is_whisper = chat.is_whisper();
                    let full_text = chat.message().to_string();
                    // System/server messages (no sender UUID) may trigger automatic /login or /register.
                    if chat.sender_uuid().is_none() && !is_whisper {
                        let _ = handle_server_auth_text(&state, &bot, &full_text).await;
                    }

                    // Resolve (sender_uuid, sender_name, command_text).
                    let (sender_uuid, sender_name, content) = match chat.sender_uuid() {
                        Some(uuid) => {
                            if !is_whisper && !state.config.allow_public_chat_commands {
                                return Ok(());
                            }
                            (uuid, chat.sender(), chat.content())
                        }
                        None if state.config.allow_plugin_whisper_fallback => {
                            let Some((name, body)) = parse_plugin_whisper(&full_text) else {
                                return Ok(());
                            };
                            let Ok(tab_list) = bot.tab_list() else {
                                return Ok(());
                            };
                            let Some(entry) = tab_list
                                .values()
                                .find(|p| p.profile.name.eq_ignore_ascii_case(&name))
                            else {
                                return Ok(());
                            };
                            (entry.profile.uuid, Some(entry.profile.name.clone()), body)
                        }
                        None => return Ok(()),
                    };

                    let Some(parsed) = parse_command(&state.config.command_prefix, &content) else {
                        return Ok(());
                    };

                    let bot_loc = lookup_bot_location(&bot);
                    let sender_loc = lookup_player_location(&bot, sender_uuid);

                    let decision = state.permission.lock().await.check(CommandGateInput {
                        sender_uuid,
                        command_name: parsed.name(),
                        is_music_command: parsed.is_music_command(),
                        is_unsafe_offline_command: parsed.is_unsafe_offline_command(),
                        bot_dim: bot_loc.as_ref().map(|l| l.dimension.as_str()),
                        bot_pos: bot_loc.as_ref().map(|l| l.pos),
                        sender_dim: sender_loc.as_ref().map(|l| l.dimension.as_str()),
                        sender_pos: sender_loc.as_ref().map(|l| l.pos),
                    });

                    if !decision.is_allowed() {
                        // Fail-closed: never leak distance or coordinates.
                        info!(cmd = parsed.name(), reason = ?decision, "Perintah ditolak");
                        return Ok(());
                    }

                    let is_owner = state.config.owner_set().contains(&sender_uuid);
                    let ctx = ActionContext {
                        sender_uuid,
                        sender_name: sender_name.clone(),
                        is_owner,
                        audio_tx: &state.audio_tx,
                        bot_cmd_tx: &state.bot_cmd_tx,
                        volume_percent: &state.volume_percent,
                        bot_state: &state.bot_state,
                        voice_state: &state.voice_state,
                        groups: &state.groups,
                        bot_client: Some(&bot),
                    };

                    if let Some(reply) = execute_command(parsed, ctx).await {
                        if let Some(name) = sender_name {
                            bot.chat(format!("/msg {name} {reply}"));
                        }
                    }
                }
                Event::Tick => {
                    if let Some(loc) = lookup_bot_location(&bot) {
                        let mut st = state.bot_state.write().await;
                        st.dimension = Some(loc.dimension);
                        st.position = Some(loc.pos);
                    }
                }
                Event::Disconnect(reason) => {
                    let mut st = state.bot_state.write().await;
                    st.connected = false;
                    warn!(reason = ?reason, "Terputus dari server Minecraft.");
                }
                _ => {}
            }
            Ok::<(), anyhow::Error>(())
        };

        let builder = ClientBuilder::new()
            .reconnect_after(reconnect_backoff_duration(0))
            .set_handler(handle_event)
            .set_state(state);

        let _ = builder.start(account, server.address.as_str()).await;
        cmd_task.abort();
        voice_task.abort();
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn run_bot_loop(
    config: AppConfig,
    audio_tx: mpsc::Sender<AudioCommand>,
    voice_tx: mpsc::Sender<VoiceCommand>,
    voice_rx: mpsc::Receiver<VoiceCommand>,
    bot_cmd_tx: mpsc::Sender<BotCommand>,
    bot_cmd_rx: mpsc::Receiver<BotCommand>,
    volume_percent: Arc<AtomicU8>,
    bot_state: Arc<RwLock<BotStateSnapshot>>,
    voice_state: Arc<RwLock<VoiceStateSnapshot>>,
    #[cfg_attr(feature = "minecraft", allow(unused_mut))] mut shutdown_rx: watch::Receiver<bool>,
) -> Result<()> {
    #[cfg(feature = "minecraft")]
    {
        azalea_runtime::start_azalea_bot(
            config,
            audio_tx,
            voice_tx,
            voice_rx,
            bot_cmd_tx,
            bot_cmd_rx,
            volume_percent,
            bot_state,
            voice_state,
            shutdown_rx,
        )
        .await
    }

    #[cfg(not(feature = "minecraft"))]
    {
        let _ = (
            &config,
            &audio_tx,
            &voice_tx,
            &bot_cmd_tx,
            &volume_percent,
            &bot_state,
            &voice_state,
        );
        // Run the voice session processor so mock/local testing works even without Azalea compiled.
        let mut voice_task = tokio::spawn(crate::voice::session::run_voice_session(
            voice_rx,
            Arc::clone(&voice_state),
        ));
        let mut bot_cmd_rx = bot_cmd_rx;
        info!(
            "Build tanpa feature `minecraft`: hanya loop voice/audio & pengujian lokal yang aktif."
        );
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                }
                cmd = bot_cmd_rx.recv() => {
                    match cmd {
                        Some(BotCommand::Quit) | None => break,
                        Some(other) => {
                            warn!(cmd = ?other, "BotCommand diabaikan (build tanpa feature minecraft)");
                        }
                    }
                }
                _ = &mut voice_task => {
                    warn!("Voice session task berakhir.");
                    break;
                }
            }
        }
        voice_task.abort();
        Ok(())
    }
}
