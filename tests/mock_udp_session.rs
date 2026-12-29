use std::sync::Arc;
use std::time::Duration;

use jukebot::voice::crypto;
use jukebot::voice::protocol::{
    MAGIC_BYTE, PKT_AUTHENTICATE, PKT_AUTHENTICATE_ACK, PKT_CONNECTION_CHECK,
    PKT_CONNECTION_CHECK_ACK, PKT_KEEP_ALIVE, PKT_MIC, PKT_PLAYER_SOUND, SecretPayload, SvcCodec,
    read_varint, write_varint,
};
use jukebot::voice::session::{
    VoiceCommand, VoiceConnectionState, VoiceStateSnapshot, run_voice_session,
};
use tokio::net::UdpSocket;
use tokio::sync::{RwLock, mpsc};
use uuid::Uuid;

fn build_server_datagram(key: &[u8; 16], plain: &[u8]) -> Vec<u8> {
    let enc = crypto::encrypt(key, plain).expect("encrypt");
    let mut out = vec![MAGIC_BYTE];
    write_varint(&mut out, enc.len() as u32);
    out.extend_from_slice(&enc);
    out
}

fn decrypt_client_datagram(key: &[u8; 16], dgram: &[u8]) -> (Uuid, Vec<u8>) {
    assert_eq!(dgram[0], MAGIC_BYTE);
    let uuid = Uuid::from_slice(&dgram[1..17]).expect("uuid");
    let (len, consumed) = read_varint(&dgram[17..]).expect("varint");
    let start = 17 + consumed;
    let enc = &dgram[start..start + len as usize];
    let plain = crypto::decrypt(key, enc).expect("decrypt");
    (uuid, plain)
}

#[tokio::test]
async fn mock_udp_handshake_single_mic_stream_and_drop_incoming_audio() {
    let server_sock = UdpSocket::bind("127.0.0.1:0").await.expect("bind");
    let server_port = server_sock.local_addr().expect("addr").port() as i32;
    let key = [0x5Au8; 16];
    let player_uuid = Uuid::from_u128(0xABCD_1234);

    let (voice_tx, voice_rx) = mpsc::channel(32);
    let voice_state = Arc::new(RwLock::new(VoiceStateSnapshot::default()));
    let session_task = tokio::spawn(run_voice_session(voice_rx, Arc::clone(&voice_state)));

    let secret = SecretPayload {
        secret: key,
        server_port,
        player_uuid,
        codec: SvcCodec::Audio,
        mtu_size: 1024,
        voice_chat_distance: 48.0,
        keep_alive_ms: 1000,
        groups_enabled: true,
        voice_host: "127.0.0.1".to_owned(),
        allow_recording: false,
    };

    voice_tx
        .send(VoiceCommand::Connect {
            host: "127.0.0.1".to_owned(),
            secret,
        })
        .await
        .expect("send connect");

    let mut buf = [0u8; 2560];
    let (n, peer) = tokio::time::timeout(Duration::from_secs(2), server_sock.recv_from(&mut buf))
        .await
        .expect("auth timeout")
        .expect("recv auth");
    let (got_uuid, plain) = decrypt_client_datagram(&key, &buf[..n]);
    assert_eq!(got_uuid, player_uuid);
    assert_eq!(plain[0], PKT_AUTHENTICATE);

    // Reply AuthenticateAck
    let ack = build_server_datagram(&key, &[PKT_AUTHENTICATE_ACK]);
    server_sock.send_to(&ack, peer).await.expect("send ack");

    // Expect ConnectionCheck
    let (n, peer) = tokio::time::timeout(Duration::from_secs(2), server_sock.recv_from(&mut buf))
        .await
        .expect("check timeout")
        .expect("recv check");
    let (_, plain) = decrypt_client_datagram(&key, &buf[..n]);
    assert_eq!(plain[0], PKT_CONNECTION_CHECK);

    // Reply ConnectionCheckAck
    let cc_ack = build_server_datagram(&key, &[PKT_CONNECTION_CHECK_ACK]);
    server_sock
        .send_to(&cc_ack, peer)
        .await
        .expect("send cc ack");

    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(
        voice_state.read().await.state,
        VoiceConnectionState::Connected
    );

    // Server sends incoming PlayerSoundPacket -> bot must silently discard it without error.
    let incoming_audio = build_server_datagram(&key, &[PKT_PLAYER_SOUND, 0x01, 0x02, 0x03]);
    server_sock
        .send_to(&incoming_audio, peer)
        .await
        .expect("send incoming audio");

    // Server sends KeepAlive -> bot must still reply KeepAlive.
    let ka = build_server_datagram(&key, &[PKT_KEEP_ALIVE]);
    server_sock.send_to(&ka, peer).await.expect("send ka");
    let (n, _) = tokio::time::timeout(Duration::from_secs(2), server_sock.recv_from(&mut buf))
        .await
        .expect("ka reply timeout")
        .expect("recv ka reply");
    let (_, plain) = decrypt_client_datagram(&key, &buf[..n]);
    assert_eq!(plain[0], PKT_KEEP_ALIVE);

    // Send a single MicPacket -> verify exactly 1 packet arrives with whispering=false.
    voice_tx
        .send(VoiceCommand::SendMic {
            opus_data: vec![0xAA, 0xBB, 0xCC],
            sequence_number: 7,
        })
        .await
        .expect("send mic");
    let (n, _) = tokio::time::timeout(Duration::from_secs(2), server_sock.recv_from(&mut buf))
        .await
        .expect("mic timeout")
        .expect("recv mic");
    let (_, plain) = decrypt_client_datagram(&key, &buf[..n]);
    assert_eq!(plain[0], PKT_MIC);
    // Verify whispering flag (last byte) is false (0) for shared proximity audio.
    assert_eq!(*plain.last().expect("whisper byte"), 0);

    let snap = voice_state.read().await;
    assert_eq!(snap.discarded_incoming_audio_packets, 1);
    assert_eq!(snap.sent_mic_packets, 1);
    drop(snap);

    voice_tx
        .send(VoiceCommand::Disconnect)
        .await
        .expect("disconnect");
    session_task.abort();
}
