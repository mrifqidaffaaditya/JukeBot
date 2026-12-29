use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::net::UdpSocket;
use tokio::sync::{RwLock, mpsc};
use tracing::{debug, info, warn};
use uuid::Uuid;

use crate::voice::protocol::{
    IncomingUdpPacket, OutgoingUdpPacket, SecretPayload, decode_server_datagram,
    encode_client_datagram,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VoiceConnectionState {
    #[default]
    Idle,
    SecretRequested,
    Authenticating,
    Checking,
    Connected,
    Backoff,
}

#[derive(Debug, Clone, Default)]
pub struct VoiceStateSnapshot {
    pub state: VoiceConnectionState,
    pub current_group_id: Option<Uuid>,
    pub current_group_name: Option<String>,
    pub discarded_incoming_audio_packets: u64,
    pub sent_mic_packets: u64,
}

impl VoiceStateSnapshot {
    pub fn distribution_label(&self) -> String {
        match &self.current_group_name {
            Some(name) => format!("group:{name}"),
            None => "proximity".to_owned(),
        }
    }
}

#[derive(Debug)]
pub enum VoiceCommand {
    Connect {
        host: String,
        secret: SecretPayload,
    },
    /// Sends a single shared Opus microphone frame for proximity (or active group) broadcast.
    SendMic {
        opus_data: Vec<u8>,
        sequence_number: i64,
    },
    /// Sends an empty MicPacket to signal end-of-stream.
    SendEndOfStream {
        sequence_number: i64,
    },
    Disconnect,
}

/// Runs the SVC UDP voice session state machine.
///
/// Design guarantees:
/// - Single shared outgoing audio stream (`MicPacket`, `whispering = false`) broadcast
///   by the SVC server around the bot's entity position (or inside the joined group).
/// - Transmit-only: any incoming voice audio packets (`0x02`/`0x03`/`0x04`) are discarded
///   immediately without decoding, buffering, recording, or forwarding.
pub async fn run_voice_session(
    mut cmd_rx: mpsc::Receiver<VoiceCommand>,
    voice_state: Arc<RwLock<VoiceStateSnapshot>>,
) {
    let mut active_socket: Option<Arc<UdpSocket>> = None;
    let mut active_secret: Option<SecretPayload> = None;
    let mut last_keep_alive = Instant::now();
    let mut keep_alive_timeout = Duration::from_secs(15);
    let mut recv_buf = [0u8; 2560];
    let mut handshake_tick = tokio::time::interval_at(
        tokio::time::Instant::now() + Duration::from_secs(1),
        Duration::from_secs(1),
    );
    handshake_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    loop {
        if let Some(socket) = active_socket.clone()
            && let Some(secret) = active_secret.clone()
        {
            tokio::select! {
                cmd = cmd_rx.recv() => {
                    match cmd {
                        Some(VoiceCommand::Connect { host, secret: new_secret }) => {
                            connect_socket(
                                &host,
                                new_secret,
                                &mut active_socket,
                                &mut active_secret,
                                &mut last_keep_alive,
                                &mut keep_alive_timeout,
                                &voice_state,
                            ).await;
                        }
                        Some(VoiceCommand::SendMic { opus_data, sequence_number }) => {
                            let is_connected = voice_state.read().await.state == VoiceConnectionState::Connected;
                            if is_connected {
                                let pkt = OutgoingUdpPacket::Mic {
                                    data: opus_data,
                                    sequence_number,
                                    whispering: false,
                                };
                                if let Ok(datagram) = encode_client_datagram(secret.player_uuid, &secret.secret, &pkt)
                                    && socket.send(&datagram).await.is_ok()
                                {
                                    voice_state.write().await.sent_mic_packets += 1;
                                }
                            }
                        }
                        Some(VoiceCommand::SendEndOfStream { sequence_number }) => {
                            let is_connected = voice_state.read().await.state == VoiceConnectionState::Connected;
                            if is_connected {
                                let pkt = OutgoingUdpPacket::Mic {
                                    data: Vec::new(),
                                    sequence_number,
                                    whispering: false,
                                };
                                if let Ok(datagram) = encode_client_datagram(secret.player_uuid, &secret.secret, &pkt) {
                                    let _ = socket.send(&datagram).await;
                                }
                            }
                        }
                        Some(VoiceCommand::Disconnect) => {
                            active_socket = None;
                            active_secret = None;
                            voice_state.write().await.state = VoiceConnectionState::Idle;
                        }
                        None => break,
                    }
                }
                recv_res = socket.recv(&mut recv_buf) => {
                    match recv_res {
                        Ok(n) => {
                            match decode_server_datagram(&secret.secret, &recv_buf[..n]) {
                                Ok(IncomingUdpPacket::IncomingAudioDiscarded { packet_id }) => {
                                    // Intentionally drop without decoding, buffering, or storing.
                                    let mut st = voice_state.write().await;
                                    st.discarded_incoming_audio_packets += 1;
                                    debug!(packet_id, "Paket audio masuk dibuang (transmit-only)");
                                }
                                Ok(IncomingUdpPacket::AuthenticateAck) => {
                                    last_keep_alive = Instant::now();
                                    let mut st = voice_state.write().await;
                                    if st.state == VoiceConnectionState::Authenticating {
                                        st.state = VoiceConnectionState::Checking;
                                        drop(st);
                                        if let Ok(dgram) = encode_client_datagram(
                                            secret.player_uuid,
                                            &secret.secret,
                                            &OutgoingUdpPacket::ConnectionCheck,
                                        ) {
                                            let _ = socket.send(&dgram).await;
                                        }
                                        info!("SVC terautentikasi; mengirim ConnectionCheck.");
                                    }
                                }
                                Ok(IncomingUdpPacket::ConnectionCheckAck) => {
                                    last_keep_alive = Instant::now();
                                    let mut st = voice_state.write().await;
                                    if st.state != VoiceConnectionState::Connected {
                                        st.state = VoiceConnectionState::Connected;
                                        info!("SVC UDP Connected (proximity transmit-only).");
                                    }
                                }
                                Ok(IncomingUdpPacket::KeepAlive) => {
                                    last_keep_alive = Instant::now();
                                    if let Ok(dgram) = encode_client_datagram(
                                        secret.player_uuid,
                                        &secret.secret,
                                        &OutgoingUdpPacket::KeepAlive,
                                    ) {
                                        let _ = socket.send(&dgram).await;
                                    }
                                }
                                Ok(IncomingUdpPacket::Ping { id, timestamp }) => {
                                    last_keep_alive = Instant::now();
                                    if let Ok(dgram) = encode_client_datagram(
                                        secret.player_uuid,
                                        &secret.secret,
                                        &OutgoingUdpPacket::Ping { id, timestamp },
                                    ) {
                                        let _ = socket.send(&dgram).await;
                                    }
                                }
                                Err(err) => {
                                    debug!(error = %err, "Datagram SVC tidak valid diabaikan");
                                }
                            }
                        }
                        Err(err) => {
                            warn!(error = %err, "Gagal menerima paket UDP SVC");
                            active_socket = None;
                            voice_state.write().await.state = VoiceConnectionState::Backoff;
                        }
                    }
                }
                _ = handshake_tick.tick() => {
                    let st = voice_state.read().await.state;
                    match st {
                        VoiceConnectionState::Authenticating => {
                            let pkt = OutgoingUdpPacket::Authenticate {
                                player_uuid: secret.player_uuid,
                                secret: secret.secret,
                            };
                            if let Ok(dgram) = encode_client_datagram(secret.player_uuid, &secret.secret, &pkt) {
                                let _ = socket.send(&dgram).await;
                            }
                        }
                        VoiceConnectionState::Checking => {
                            if let Ok(dgram) = encode_client_datagram(
                                secret.player_uuid,
                                &secret.secret,
                                &OutgoingUdpPacket::ConnectionCheck,
                            ) {
                                let _ = socket.send(&dgram).await;
                            }
                        }
                        VoiceConnectionState::Connected
                            if last_keep_alive.elapsed() > keep_alive_timeout =>
                        {
                            warn!("Keep-alive SVC timeout; beralih ke state Backoff.");
                            active_socket = None;
                            voice_state.write().await.state = VoiceConnectionState::Backoff;
                        }
                        _ => {}
                    }
                }
            }
        } else {
            match cmd_rx.recv().await {
                Some(VoiceCommand::Connect { host, secret }) => {
                    connect_socket(
                        &host,
                        secret,
                        &mut active_socket,
                        &mut active_secret,
                        &mut last_keep_alive,
                        &mut keep_alive_timeout,
                        &voice_state,
                    )
                    .await;
                }
                Some(VoiceCommand::Disconnect) => {
                    voice_state.write().await.state = VoiceConnectionState::Idle;
                }
                Some(VoiceCommand::SendMic { .. } | VoiceCommand::SendEndOfStream { .. }) => {
                    // Not connected; drop frame silently.
                }
                None => break,
            }
        }
    }
}

async fn connect_socket(
    host: &str,
    secret: SecretPayload,
    active_socket: &mut Option<Arc<UdpSocket>>,
    active_secret: &mut Option<SecretPayload>,
    last_keep_alive: &mut Instant,
    keep_alive_timeout: &mut Duration,
    voice_state: &Arc<RwLock<VoiceStateSnapshot>>,
) {
    let target = format!("{host}:{}", secret.server_port);
    let socket = match UdpSocket::bind("0.0.0.0:0").await {
        Ok(s) => s,
        Err(err) => {
            warn!(error = %err, "Gagal bind socket UDP lokal untuk SVC");
            voice_state.write().await.state = VoiceConnectionState::Backoff;
            return;
        }
    };
    if let Err(err) = socket.connect(&target).await {
        warn!(error = %err, target = %target, "Gagal menghubungkan socket UDP ke server SVC");
        voice_state.write().await.state = VoiceConnectionState::Backoff;
        return;
    }

    let socket = Arc::new(socket);
    let ka_ms = secret.keep_alive_ms.max(1000) as u64;
    *keep_alive_timeout = Duration::from_millis(ka_ms.saturating_mul(10));
    *last_keep_alive = Instant::now();

    let pkt = OutgoingUdpPacket::Authenticate {
        player_uuid: secret.player_uuid,
        secret: secret.secret,
    };
    if let Ok(dgram) = encode_client_datagram(secret.player_uuid, &secret.secret, &pkt) {
        let _ = socket.send(&dgram).await;
    }

    *active_socket = Some(socket);
    *active_secret = Some(secret);
    voice_state.write().await.state = VoiceConnectionState::Authenticating;
    info!(target = %target, "Socket UDP SVC terbuka; mengirim Authenticate.");
}
