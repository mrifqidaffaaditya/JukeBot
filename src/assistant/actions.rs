use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use tokio::sync::{RwLock, mpsc, oneshot};
use uuid::Uuid;

use crate::assistant::commands::BotParsedCommand;
use crate::audio::player::{AudioCommand, LoopMode};
use crate::bot::{BotCommand, BotStateSnapshot};
use crate::voice::protocol::ClientGroup;
use crate::voice::session::VoiceStateSnapshot;

pub struct ActionContext<'a> {
    pub sender_uuid: Uuid,
    pub sender_name: Option<String>,
    pub is_owner: bool,
    pub audio_tx: &'a mpsc::Sender<AudioCommand>,
    pub bot_cmd_tx: &'a mpsc::Sender<BotCommand>,
    pub volume_percent: &'a Arc<AtomicU8>,
    pub bot_state: &'a Arc<RwLock<BotStateSnapshot>>,
    pub voice_state: &'a Arc<RwLock<VoiceStateSnapshot>>,
    pub groups: &'a Arc<RwLock<HashMap<Uuid, ClientGroup>>>,
    #[cfg(feature = "minecraft")]
    pub bot_client: Option<&'a azalea::Client>,
}

async fn is_loop_locked_for_non_owner(ctx: &ActionContext<'_>) -> bool {
    if ctx.is_owner {
        return false;
    }
    let (tx, rx) = oneshot::channel();
    if ctx.audio_tx.send(AudioCommand::Snapshot(tx)).await.is_err() {
        return false;
    }
    rx.await
        .map(|snap| snap.loop_mode != LoopMode::Off)
        .unwrap_or(false)
}

/// Executes a parsed, already-authorized deterministic command.
/// Never leaks sensitive coordinates when returning status from a remote owner command.
pub async fn execute_command(cmd: BotParsedCommand, ctx: ActionContext<'_>) -> Option<String> {
    match cmd {
        BotParsedCommand::Help => Some(
            "Perintah: !help !status !ping !play <file> !queue !skip !pause !resume !stop !vol <0-100> !loop [track|queue|off] !join <grup> [pw] !leave !come !follow <player> !goto x y z !halt !say <teks> !quit"
                .to_owned(),
        ),
        BotParsedCommand::Ping => Some("pong".to_owned()),
        BotParsedCommand::Status => {
            let bot = ctx.bot_state.read().await;
            let voice = ctx.voice_state.read().await;
            let (tx, rx) = oneshot::channel();
            let _ = ctx.audio_tx.send(AudioCommand::Snapshot(tx)).await;
            let audio_info = match rx.await {
                Ok(snap) => format!(
                    "audio={} track={} vol={}% loop={} queue={}",
                    snap.state.as_str(),
                    snap.current_track.as_deref().unwrap_or("-"),
                    snap.volume,
                    snap.loop_mode.as_str(),
                    snap.queue.len()
                ),
                Err(_) => "audio=unknown".to_owned(),
            };
            Some(format!(
                "voice={:?} mode={} svc={} {}",
                voice.state,
                voice.distribution_label(),
                bot.server_has_svc,
                audio_info
            ))
        }
        BotParsedCommand::Play(name) => {
            if is_loop_locked_for_non_owner(&ctx).await {
                return Some("Musik sedang dikunci dalam mode loop oleh owner.".to_owned());
            }
            let (tx, rx) = oneshot::channel();
            if ctx
                .audio_tx
                .send(AudioCommand::Enqueue { name, reply: tx })
                .await
                .is_err()
            {
                return Some("Audio player tidak aktif.".to_owned());
            }
            match rx.await {
                Ok(Ok(msg)) => Some(msg),
                Ok(Err(err)) => Some(err),
                Err(_) => Some("Gagal menambahkan lagu ke antrean.".to_owned()),
            }
        }
        BotParsedCommand::Queue => {
            let (tx, rx) = oneshot::channel();
            let _ = ctx.audio_tx.send(AudioCommand::Snapshot(tx)).await;
            match rx.await {
                Ok(snap) => {
                    if snap.queue.is_empty() && snap.current_track.is_none() {
                        Some(format!(
                            "Antrean kosong (loop={}).",
                            snap.loop_mode.as_str()
                        ))
                    } else {
                        let now = snap.current_track.as_deref().unwrap_or("-");
                        let list = if snap.queue.is_empty() {
                            "-".to_owned()
                        } else {
                            snap.queue.iter().take(5).cloned().collect::<Vec<_>>().join(", ")
                        };
                        Some(format!(
                            "Sedang diputar: {now} | Loop: {} | Berikutnya: {list}",
                            snap.loop_mode.as_str()
                        ))
                    }
                }
                Err(_) => Some("Gagal membaca antrean.".to_owned()),
            }
        }
        BotParsedCommand::Skip => {
            if is_loop_locked_for_non_owner(&ctx).await {
                return Some("Musik sedang dikunci dalam mode loop oleh owner.".to_owned());
            }
            let _ = ctx.audio_tx.send(AudioCommand::Skip).await;
            Some("Lagu dilewati.".to_owned())
        }
        BotParsedCommand::Pause => {
            if is_loop_locked_for_non_owner(&ctx).await {
                return Some("Musik sedang dikunci dalam mode loop oleh owner.".to_owned());
            }
            let _ = ctx.audio_tx.send(AudioCommand::Pause).await;
            Some("Pemutaran dijeda.".to_owned())
        }
        BotParsedCommand::Resume => {
            if is_loop_locked_for_non_owner(&ctx).await {
                return Some("Musik sedang dikunci dalam mode loop oleh owner.".to_owned());
            }
            let _ = ctx.audio_tx.send(AudioCommand::Resume).await;
            Some("Pemutaran dilanjutkan.".to_owned())
        }
        BotParsedCommand::Stop => {
            if is_loop_locked_for_non_owner(&ctx).await {
                return Some("Musik sedang dikunci dalam mode loop oleh owner.".to_owned());
            }
            let _ = ctx.audio_tx.send(AudioCommand::Stop).await;
            Some("Pemutaran dihentikan dan antrean dibersihkan.".to_owned())
        }
        BotParsedCommand::Vol(vol) => {
            if is_loop_locked_for_non_owner(&ctx).await {
                return Some("Musik sedang dikunci dalam mode loop oleh owner.".to_owned());
            }
            let clamped = vol.min(100);
            ctx.volume_percent.store(clamped, Ordering::Relaxed);
            let _ = ctx.audio_tx.send(AudioCommand::SetVolume(clamped)).await;
            Some(format!("Volume diatur ke {clamped}%."))
        }
        BotParsedCommand::Loop(mode) => {
            let (tx, rx) = oneshot::channel();
            if ctx
                .audio_tx
                .send(AudioCommand::SetLoop { mode, reply: tx })
                .await
                .is_err()
            {
                return Some("Audio player tidak aktif.".to_owned());
            }
            match rx.await {
                Ok(new_mode) => Some(format!("Mode loop diatur ke: {}.", new_mode.as_str())),
                Err(_) => Some("Gagal mengatur mode loop.".to_owned()),
            }
        }
        BotParsedCommand::Join { group, password } => {
            let found = {
                let groups = ctx.groups.read().await;
                groups
                    .values()
                    .find(|g| g.name.eq_ignore_ascii_case(&group))
                    .cloned()
            };
            let Some(target) = found else {
                return Some(format!("Grup voice `{group}` tidak ditemukan."));
            };
            let payload = match crate::voice::protocol::encode_join_group_payload(
                target.id,
                password.as_deref(),
            ) {
                Ok(p) => p,
                Err(_) => return Some("Password grup tidak valid.".to_owned()),
            };
            let _ = ctx
                .bot_cmd_tx
                .send(BotCommand::SendCustomPayload {
                    channel: crate::voice::protocol::CH_SET_GROUP.to_owned(),
                    data: payload,
                })
                .await;
            Some(format!(
                "Meminta gabung grup `{}` (tipe: {}).",
                target.name,
                target.group_type.as_label()
            ))
        }
        BotParsedCommand::Leave => {
            let _ = ctx
                .bot_cmd_tx
                .send(BotCommand::SendCustomPayload {
                    channel: crate::voice::protocol::CH_LEAVE_GROUP.to_owned(),
                    data: Vec::new(),
                })
                .await;
            let mut vst = ctx.voice_state.write().await;
            vst.current_group_id = None;
            vst.current_group_name = None;
            Some("Keluar dari grup voice; kembali ke mode proximity.".to_owned())
        }
        BotParsedCommand::Come => {
            let _ = ctx.bot_cmd_tx.send(BotCommand::Come(ctx.sender_uuid)).await;
            Some("Bergerak menuju posisimu.".to_owned())
        }
        BotParsedCommand::Follow(player) => {
            let _ = ctx.bot_cmd_tx.send(BotCommand::Follow(player.clone())).await;
            Some(format!("Mengikuti {player}."))
        }
        BotParsedCommand::Goto { x, y, z } => {
            let _ = ctx.bot_cmd_tx.send(BotCommand::Goto { x, y, z }).await;
            Some("Bergerak menuju target.".to_owned())
        }
        BotParsedCommand::Halt => {
            let _ = ctx.bot_cmd_tx.send(BotCommand::Halt).await;
            Some("Gerakan dihentikan.".to_owned())
        }
        BotParsedCommand::Say(text) => {
            let _ = ctx.bot_cmd_tx.send(BotCommand::Say(text)).await;
            None
        }
        BotParsedCommand::Quit => {
            let _ = ctx.audio_tx.send(AudioCommand::Stop).await;
            let _ = ctx.bot_cmd_tx.send(BotCommand::Quit).await;
            Some("Keluar dengan rapi.".to_owned())
        }
    }
}
