use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU8;

use anyhow::{Context, Result};
use tokio::sync::mpsc;
use tracing::{info, warn};

use jukebot::audio::player::{AudioCommand, AudioPlayer};
use jukebot::bot::{BotCommand, BotStateSnapshot, run_bot_loop};
use jukebot::config::{AppConfig, AuthMode};
use jukebot::voice::session::{VoiceCommand, VoiceStateSnapshot};

fn parse_config_path() -> PathBuf {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if (arg == "-c" || arg == "--config")
            && let Some(path) = args.next()
        {
            return PathBuf::from(path);
        }
        if let Some(stripped) = arg.strip_prefix("--config=") {
            return PathBuf::from(stripped);
        }
    }
    PathBuf::from("config.toml")
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_target(false)
        .init();

    let config_path = parse_config_path();
    let config = AppConfig::load_from_path(&config_path)
        .with_context(|| format!("gagal memuat konfigurasi dari {}", config_path.display()))?;
    let active_server = config
        .active_server()
        .context("profil server aktif tidak ditemukan")?
        .clone();

    info!(
        profile = %config.active,
        address = %active_server.address,
        auth = ?active_server.auth,
        voice_enabled = active_server.voice,
        enforce_distance = config.enforce_command_distance,
        max_distance = config.command_max_distance,
        allow_nearby_music = config.allow_nearby_music_commands,
        "JukeBot starting (proximity audio only; AI voice chat disabled)"
    );

    if active_server.auth == AuthMode::Offline {
        warn!(
            "Mode offline aktif: UUID pengirim dapat dipalsukan oleh pemain lain. \
             Perintah gerak/chat dinonaktifkan kecuali allow_unsafe_offline_commands = true."
        );
    }

    let volume_percent = Arc::new(AtomicU8::new(config.default_volume));
    let (audio_tx, audio_rx) = mpsc::channel::<AudioCommand>(32);
    let (voice_tx, voice_rx) = mpsc::channel::<VoiceCommand>(64);
    let (bot_cmd_tx, bot_cmd_rx) = mpsc::channel::<BotCommand>(32);

    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);

    let audio_player = AudioPlayer::new(
        config.music_dir.clone(),
        Arc::clone(&volume_percent),
        voice_tx.clone(),
    );
    let audio_handle = tokio::spawn(audio_player.run(audio_rx));

    let bot_state = Arc::new(tokio::sync::RwLock::new(BotStateSnapshot::default()));
    let voice_state = Arc::new(tokio::sync::RwLock::new(VoiceStateSnapshot::default()));

    let bot_config = config.clone();
    let bot_handle = tokio::spawn(run_bot_loop(
        bot_config,
        audio_tx,
        voice_tx,
        voice_rx,
        bot_cmd_tx,
        bot_cmd_rx,
        volume_percent,
        bot_state,
        voice_state,
        shutdown_rx,
    ));

    tokio::select! {
        ctrl = tokio::signal::ctrl_c() => {
            if let Err(err) = ctrl {
                warn!(error = %err, "gagal menunggu sinyal ctrl-c");
            }
            info!("Sinyal shutdown diterima, keluar dengan rapi...");
            let _ = shutdown_tx.send(true);
        }
        res = bot_handle => {
            match res {
                Ok(Ok(())) => info!("Loop bot selesai dengan rapi."),
                Ok(Err(err)) => warn!(error = %err, "Loop bot berhenti dengan error."),
                Err(err) => warn!(error = %err, "Task bot panic/dibatalkan."),
            }
            let _ = shutdown_tx.send(true);
        }
    }

    audio_handle.abort();
    let _ = audio_handle.await;

    info!("JukeBot berhenti.");
    Ok(())
}
