use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::sync::{mpsc, oneshot};
use tracing::{info, warn};

use crate::audio::decode::{resolve_track_path, spawn_ffmpeg_decoder, stop_ffmpeg_decoder};
use crate::voice::protocol::FRAME_SIZE;
use crate::voice::session::VoiceCommand;

pub const FRAME_BYTES: usize = FRAME_SIZE * 2; // 960 samples * 2 bytes (i16 le)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackState {
    Stopped,
    Playing,
    Paused,
}

impl PlaybackState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Playing => "playing",
            Self::Paused => "paused",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoopMode {
    #[default]
    Off,
    Track,
    Queue,
}

impl LoopMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Track => "track",
            Self::Queue => "queue",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AudioSnapshot {
    pub state: PlaybackState,
    pub current_track: Option<String>,
    pub queue: Vec<String>,
    pub volume: u8,
    pub loop_mode: LoopMode,
}

#[derive(Debug)]
pub enum AudioCommand {
    Enqueue {
        name: String,
        reply: oneshot::Sender<Result<String, String>>,
    },
    Skip,
    Pause,
    Resume,
    Stop,
    SetVolume(u8),
    SetLoop {
        mode: Option<LoopMode>,
        reply: oneshot::Sender<LoopMode>,
    },
    Snapshot(oneshot::Sender<AudioSnapshot>),
}

/// Scales a 960-sample 48 kHz mono PCM frame by `volume_percent` (clamped to `0..=100`).
pub fn scale_frame_volume(frame: &mut [i16; FRAME_SIZE], volume_percent: u8) {
    let gain = volume_percent.min(100) as f32 / 100.0;
    for sample in frame.iter_mut() {
        let scaled = (*sample as f32) * gain;
        *sample = scaled.clamp(i16::MIN as f32, i16::MAX as f32) as i16;
    }
}

/// Encodes one 20 ms 48 kHz mono PCM frame to Opus when compiled with `--features opus`.
/// When built without `opus`, falls back to returning an empty error notice so unit tests
/// and non-Opus builds can still compile cleanly.
struct AudioEncoder {
    #[cfg(feature = "opus")]
    inner: opus::Encoder,
}

impl AudioEncoder {
    fn new() -> Result<Self, String> {
        #[cfg(feature = "opus")]
        {
            let inner = opus::Encoder::new(
                crate::voice::protocol::SAMPLE_RATE,
                opus::Channels::Mono,
                opus::Application::Audio,
            )
            .map_err(|e| format!("gagal inisialisasi encoder Opus: {e}"))?;
            Ok(Self { inner })
        }
        #[cfg(not(feature = "opus"))]
        {
            Ok(Self {})
        }
    }

    fn encode_frame(&mut self, frame: &[i16; FRAME_SIZE], out: &mut [u8]) -> Result<usize, String> {
        #[cfg(feature = "opus")]
        {
            self.inner
                .encode(frame, out)
                .map_err(|e| format!("gagal encode frame Opus: {e}"))
        }
        #[cfg(not(feature = "opus"))]
        {
            let _ = (frame, out);
            Err("Opus encoder tidak aktif (aktifkan feature `opus`)".to_owned())
        }
    }
}

/// Single shared proximity audio player.
///
/// There is exactly ONE global queue and ONE outgoing Opus stream emitted via
/// `VoiceCommand::SendMic`. Spatial distribution to all nearby players is handled
/// by the Simple Voice Chat server around the bot's entity position.
pub struct AudioPlayer {
    music_dir: PathBuf,
    volume_percent: Arc<AtomicU8>,
    voice_tx: mpsc::Sender<VoiceCommand>,
    queue: VecDeque<(String, PathBuf)>,
    current_track: Option<(String, PathBuf)>,
    state: PlaybackState,
    loop_mode: LoopMode,
    seq: i64,
}

impl AudioPlayer {
    pub fn new(
        music_dir: PathBuf,
        volume_percent: Arc<AtomicU8>,
        voice_tx: mpsc::Sender<VoiceCommand>,
    ) -> Self {
        Self {
            music_dir,
            volume_percent,
            voice_tx,
            queue: VecDeque::new(),
            current_track: None,
            state: PlaybackState::Stopped,
            loop_mode: LoopMode::Off,
            seq: 0,
        }
    }

    fn snapshot(&self) -> AudioSnapshot {
        AudioSnapshot {
            state: self.state,
            current_track: self.current_track.as_ref().map(|(name, _)| name.clone()),
            queue: self.queue.iter().map(|(name, _)| name.clone()).collect(),
            volume: self.volume_percent.load(Ordering::Relaxed).min(100),
            loop_mode: self.loop_mode,
        }
    }

    pub async fn run(mut self, mut cmd_rx: mpsc::Receiver<AudioCommand>) {
        let mut encoder = match AudioEncoder::new() {
            Ok(enc) => Some(enc),
            Err(err) => {
                warn!(error = %err, "AudioPlayer berjalan tanpa encoder Opus aktif");
                None
            }
        };

        let mut active_child: Option<tokio::process::Child> = None;
        let mut active_stdout: Option<tokio::process::ChildStdout> = None;
        let mut tick = tokio::time::interval(Duration::from_millis(20));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut pcm_buf = [0u8; FRAME_BYTES];
        let mut opus_buf = [0u8; crate::voice::protocol::MAX_OPUS_PAYLOAD_SIZE];

        loop {
            if self.state == PlaybackState::Playing
                && let Some(stdout) = active_stdout.as_mut()
            {
                tokio::select! {
                    biased;
                    // Prioritize control commands (especially !stop) over audio ticks.
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Some(c) => {
                                self.handle_command(
                                    c,
                                    &mut active_child,
                                    &mut active_stdout,
                                ).await;
                            }
                            None => break,
                        }
                    }
                    _ = tick.tick() => {
                        match stdout.read_exact(&mut pcm_buf).await {
                            Ok(_) => {
                                let mut frame = [0i16; FRAME_SIZE];
                                for (i, chunk) in pcm_buf.as_chunks::<2>().0.iter().enumerate() {
                                    frame[i] = i16::from_le_bytes([chunk[0], chunk[1]]);
                                }
                                let vol = self.volume_percent.load(Ordering::Relaxed).min(100);
                                scale_frame_volume(&mut frame, vol);

                                if let Some(enc) = encoder.as_mut() {
                                    match enc.encode_frame(&frame, &mut opus_buf) {
                                        Ok(n) => {
                                            let _ = self.voice_tx.send(VoiceCommand::SendMic {
                                                opus_data: opus_buf[..n].to_vec(),
                                                sequence_number: self.seq,
                                            }).await;
                                            self.seq += 1;
                                        }
                                        Err(err) => {
                                            warn!(error = %err, "Gagal mengirim frame Opus; menghentikan track");
                                            self.stop_current(&mut active_child, &mut active_stdout).await;
                                        }
                                    }
                                }
                            }
                            Err(_) => {
                                // EOF or decoder stopped: finish current track and advance queue.
                                self.finish_current_track(&mut active_child, &mut active_stdout).await;
                                self.start_next_if_available(&mut active_child, &mut active_stdout);
                            }
                        }
                    }
                }
            } else {
                match cmd_rx.recv().await {
                    Some(c) => {
                        self.handle_command(c, &mut active_child, &mut active_stdout)
                            .await;
                        if self.state == PlaybackState::Stopped {
                            self.start_next_if_available(&mut active_child, &mut active_stdout);
                        }
                    }
                    None => break,
                }
            }
        }

        if let Some(child) = active_child.take() {
            stop_ffmpeg_decoder(child).await;
        }
    }

    async fn handle_command(
        &mut self,
        cmd: AudioCommand,
        active_child: &mut Option<tokio::process::Child>,
        active_stdout: &mut Option<tokio::process::ChildStdout>,
    ) {
        match cmd {
            AudioCommand::Enqueue { name, reply } => {
                match resolve_track_path(&self.music_dir, &name) {
                    Ok(path) => {
                        self.queue.push_back((name.clone(), path));
                        let _ = reply.send(Ok(format!("Ditambahkan ke antrean: {name}")));
                    }
                    Err(err) => {
                        let _ = reply.send(Err(err.to_string()));
                    }
                }
            }
            AudioCommand::Skip => {
                if self.loop_mode == LoopMode::Queue
                    && let Some(track) = self.current_track.clone()
                {
                    self.queue.push_back(track);
                }
                self.stop_current(active_child, active_stdout).await;
                self.start_next_if_available(active_child, active_stdout);
            }
            AudioCommand::Pause => {
                if self.state == PlaybackState::Playing {
                    self.state = PlaybackState::Paused;
                    let _ = self
                        .voice_tx
                        .send(VoiceCommand::SendEndOfStream {
                            sequence_number: self.seq,
                        })
                        .await;
                    self.seq += 1;
                }
            }
            AudioCommand::Resume => {
                if self.state == PlaybackState::Paused && active_stdout.is_some() {
                    self.state = PlaybackState::Playing;
                }
            }
            AudioCommand::Stop => {
                self.queue.clear();
                self.loop_mode = LoopMode::Off;
                self.stop_current(active_child, active_stdout).await;
            }
            AudioCommand::SetVolume(vol) => {
                self.volume_percent.store(vol.min(100), Ordering::Relaxed);
            }
            AudioCommand::SetLoop { mode, reply } => {
                let next = match mode {
                    Some(m) => m,
                    None => match self.loop_mode {
                        LoopMode::Off => LoopMode::Track,
                        LoopMode::Track | LoopMode::Queue => LoopMode::Off,
                    },
                };
                self.loop_mode = next;
                info!(loop_mode = next.as_str(), "Mode loop diperbarui");
                let _ = reply.send(next);
            }
            AudioCommand::Snapshot(reply) => {
                let _ = reply.send(self.snapshot());
            }
        }
    }

    async fn stop_current(
        &mut self,
        active_child: &mut Option<tokio::process::Child>,
        active_stdout: &mut Option<tokio::process::ChildStdout>,
    ) {
        self.state = PlaybackState::Stopped;
        self.current_track = None;
        active_stdout.take();
        if let Some(child) = active_child.take() {
            stop_ffmpeg_decoder(child).await;
        }
        let _ = self
            .voice_tx
            .send(VoiceCommand::SendEndOfStream {
                sequence_number: self.seq,
            })
            .await;
        self.seq += 1;
    }

    async fn finish_current_track(
        &mut self,
        active_child: &mut Option<tokio::process::Child>,
        active_stdout: &mut Option<tokio::process::ChildStdout>,
    ) {
        if let Some(track) = self.current_track.clone() {
            match self.loop_mode {
                LoopMode::Track => self.queue.push_front(track),
                LoopMode::Queue => self.queue.push_back(track),
                LoopMode::Off => {}
            }
        }
        self.stop_current(active_child, active_stdout).await;
    }

    fn start_next_if_available(
        &mut self,
        active_child: &mut Option<tokio::process::Child>,
        active_stdout: &mut Option<tokio::process::ChildStdout>,
    ) {
        while let Some((name, path)) = self.queue.pop_front() {
            match spawn_ffmpeg_decoder(&path) {
                Ok(mut child) => {
                    if let Some(stdout) = child.stdout.take() {
                        info!(track = %name, "Memulai pemutaran audio proximity bersama");
                        self.current_track = Some((name, path));
                        self.state = PlaybackState::Playing;
                        *active_stdout = Some(stdout);
                        *active_child = Some(child);
                        return;
                    }
                    warn!(track = %name, "FFmpeg stdout tidak tersedia");
                }
                Err(err) => {
                    warn!(track = %name, error = %err, "Gagal menjalankan FFmpeg untuk track");
                }
            }
        }
    }
}
