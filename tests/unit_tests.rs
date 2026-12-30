use std::collections::HashSet;
use std::time::{Duration, Instant};

use jukebot::assistant::commands::{BotParsedCommand, parse_command, parse_plugin_whisper};
use jukebot::assistant::permission::{
    CommandGateInput, GateDecision, PermissionChecker, WorldPos, is_within_range,
};
use jukebot::audio::decode::resolve_track_path;
use jukebot::audio::player::{LoopMode, scale_frame_volume};
use jukebot::bot::auth_plugin::{
    AuthPluginAction, AuthPluginHandler, AuthPluginKind, AuthPluginStatus,
};
use jukebot::bot::{is_permanent_disconnect_reason, reconnect_backoff_duration};
use jukebot::config::{AppConfig, ServerAuthConfig};
use jukebot::voice::crypto;
use jukebot::voice::protocol::{
    FRAME_SIZE, IncomingUdpPacket, MAGIC_BYTE, OutgoingUdpPacket, PKT_AUTHENTICATE,
    PKT_AUTHENTICATE_ACK, PKT_CONNECTION_CHECK_ACK, PKT_GROUP_SOUND, PKT_KEEP_ALIVE,
    PKT_LOCATION_SOUND, PKT_MIC, PKT_PING, PKT_PLAYER_SOUND, decode_incoming_plaintext,
    decode_server_datagram, encode_client_datagram, encode_join_group_payload,
    encode_outgoing_plaintext, parse_add_group_payload, parse_joined_group_payload, read_varint,
    write_varint,
};
use uuid::Uuid;

#[test]
fn varint_roundtrip_and_invalid() {
    for val in [0u32, 1, 127, 128, 300, 16_384, u32::MAX] {
        let mut buf = Vec::new();
        write_varint(&mut buf, val);
        let (decoded, len) = read_varint(&buf).expect("valid varint");
        assert_eq!(decoded, val);
        assert_eq!(len, buf.len());
    }
    assert!(read_varint(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x01]).is_err());
    assert!(read_varint(&[]).is_err());
}

#[test]
fn crypto_roundtrip_and_tamper_detection() {
    let key = [0x42u8; 16];
    let plain = b"jukebot-svc-test-payload";
    let enc = crypto::encrypt(&key, plain).expect("encrypt");
    let dec = crypto::decrypt(&key, &enc).expect("decrypt");
    assert_eq!(dec, plain);

    // Flip one byte in ciphertext/tag -> must fail authentication.
    let mut tampered = enc.clone();
    let last = tampered.len() - 1;
    tampered[last] ^= 0xFF;
    assert!(crypto::decrypt(&key, &tampered).is_err());

    // Wrong key -> must fail.
    let wrong_key = [0x99u8; 16];
    assert!(crypto::decrypt(&wrong_key, &enc).is_err());

    // Too short -> must fail without panic.
    assert!(crypto::decrypt(&key, &[1, 2, 3]).is_err());
}

#[test]
fn incoming_audio_packets_are_discarded_safely() {
    for id in [PKT_PLAYER_SOUND, PKT_GROUP_SOUND, PKT_LOCATION_SOUND] {
        // Even with arbitrary trailing garbage, incoming audio is dropped without parsing/decoding.
        let pkt = decode_incoming_plaintext(&[id, 0xDE, 0xAD, 0xBE, 0xEF]).expect("discard");
        assert_eq!(
            pkt,
            IncomingUdpPacket::IncomingAudioDiscarded { packet_id: id }
        );
    }
}

#[test]
fn outgoing_and_incoming_packet_codecs() {
    let key = [0x11u8; 16];
    let uuid = Uuid::from_u128(0x0123_4567_89AB_CDEF_0123_4567_89AB_CDEF);

    let mic = OutgoingUdpPacket::Mic {
        data: vec![1, 2, 3, 4],
        sequence_number: 42,
        whispering: false,
    };
    let plain = encode_outgoing_plaintext(&mic).expect("mic encode");
    assert_eq!(plain[0], PKT_MIC);
    let dgram = encode_client_datagram(uuid, &key, &mic).expect("datagram");
    assert_eq!(dgram[0], MAGIC_BYTE);
    assert_eq!(&dgram[1..17], uuid.as_bytes());

    let auth = OutgoingUdpPacket::Authenticate {
        player_uuid: uuid,
        secret: key,
    };
    let auth_plain = encode_outgoing_plaintext(&auth).expect("auth encode");
    assert_eq!(auth_plain[0], PKT_AUTHENTICATE);
    assert_eq!(auth_plain.len(), 1 + 16 + 16);

    // Server datagram with KeepAlive & malformed truncated payload
    let ka_enc = crypto::encrypt(&key, &[PKT_KEEP_ALIVE]).expect("enc");
    let mut server_dgram = vec![MAGIC_BYTE];
    write_varint(&mut server_dgram, ka_enc.len() as u32);
    server_dgram.extend_from_slice(&ka_enc);
    assert_eq!(
        decode_server_datagram(&key, &server_dgram).expect("ka"),
        IncomingUdpPacket::KeepAlive
    );

    assert_eq!(
        decode_incoming_plaintext(&[PKT_AUTHENTICATE_ACK]).expect("ack"),
        IncomingUdpPacket::AuthenticateAck
    );
    assert_eq!(
        decode_incoming_plaintext(&[PKT_CONNECTION_CHECK_ACK]).expect("cc ack"),
        IncomingUdpPacket::ConnectionCheckAck
    );

    let mut ping = vec![PKT_PING];
    ping.extend_from_slice(uuid.as_bytes());
    ping.extend_from_slice(&12345i64.to_be_bytes());
    assert_eq!(
        decode_incoming_plaintext(&ping).expect("ping"),
        IncomingUdpPacket::Ping {
            id: uuid,
            timestamp: 12345
        }
    );

    // Truncated/invalid inputs must return Err, never panic.
    assert!(decode_server_datagram(&key, &[]).is_err());
    assert!(decode_server_datagram(&key, &[0x00, 0x01, 0x02]).is_err());
    assert!(decode_incoming_plaintext(&[]).is_err());
    assert!(decode_incoming_plaintext(&[PKT_PING, 1, 2]).is_err());
    assert!(decode_incoming_plaintext(&[0xFE]).is_err());
}

#[test]
fn group_payload_encoding_and_decoding() {
    let gid = Uuid::from_u128(99);
    let join_pw = encode_join_group_payload(gid, Some("rahasia")).expect("join pw");
    assert_eq!(&join_pw[..16], gid.as_bytes());
    assert_eq!(join_pw[16], 1);

    let join_no_pw = encode_join_group_payload(gid, None).expect("join no pw");
    assert_eq!(join_no_pw.len(), 17);
    assert_eq!(join_no_pw[16], 0);

    // AddGroupPacket wire format
    let mut add = Vec::new();
    add.extend_from_slice(gid.as_bytes());
    write_varint(&mut add, 5);
    add.extend_from_slice(b"Music");
    add.push(1); // has_password
    add.push(0); // persistent
    add.push(0); // hidden
    add.extend_from_slice(&1i16.to_be_bytes()); // OPEN
    let group = parse_add_group_payload(&add).expect("add group");
    assert_eq!(group.name, "Music");
    assert!(group.has_password);

    // JoinedGroupPacket wire format
    let mut joined = vec![1u8];
    joined.extend_from_slice(gid.as_bytes());
    joined.push(0); // wrong_password = false
    let parsed = parse_joined_group_payload(&joined).expect("joined");
    assert_eq!(parsed.group_id, Some(gid));
    assert!(!parsed.wrong_password);
}

#[test]
fn volume_scaling_and_clamping() {
    let mut frame = [1000i16; FRAME_SIZE];
    scale_frame_volume(&mut frame, 50);
    assert_eq!(frame[0], 500);

    let mut frame_zero = [1000i16; FRAME_SIZE];
    scale_frame_volume(&mut frame_zero, 0);
    assert_eq!(frame_zero[0], 0);

    let mut frame_over = [1000i16; FRAME_SIZE];
    scale_frame_volume(&mut frame_over, 250);
    assert_eq!(frame_over[0], 1000);
}

#[test]
fn is_within_range_edge_cases() {
    let origin = WorldPos {
        x: 0.0,
        y: 64.0,
        z: 0.0,
    };

    // Inside and exactly on boundary
    assert!(is_within_range(
        "minecraft:overworld",
        origin,
        "minecraft:overworld",
        WorldPos {
            x: 16.0,
            y: 64.0,
            z: 0.0,
        },
        16.0
    ));
    assert!(is_within_range(
        "minecraft:overworld",
        origin,
        "minecraft:overworld",
        WorldPos {
            x: 3.0,
            y: 68.0,
            z: 0.0,
        },
        16.0
    ));

    // Outside radius
    assert!(!is_within_range(
        "minecraft:overworld",
        origin,
        "minecraft:overworld",
        WorldPos {
            x: 16.01,
            y: 64.0,
            z: 0.0,
        },
        16.0
    ));

    // Different dimension
    assert!(!is_within_range(
        "minecraft:overworld",
        origin,
        "minecraft:the_nether",
        origin,
        16.0
    ));

    // Non-finite coordinates and invalid max_distance
    assert!(!is_within_range(
        "minecraft:overworld",
        origin,
        "minecraft:overworld",
        WorldPos {
            x: f64::NAN,
            y: 64.0,
            z: 0.0,
        },
        16.0
    ));
    assert!(!is_within_range(
        "minecraft:overworld",
        origin,
        "minecraft:overworld",
        WorldPos {
            x: f64::INFINITY,
            y: 64.0,
            z: 0.0,
        },
        16.0
    ));
    assert!(!is_within_range(
        "minecraft:overworld",
        origin,
        "minecraft:overworld",
        origin,
        0.0
    ));
    assert!(!is_within_range(
        "minecraft:overworld",
        origin,
        "minecraft:overworld",
        origin,
        -5.0
    ));
    assert!(!is_within_range(
        "minecraft:overworld",
        origin,
        "minecraft:overworld",
        origin,
        f64::NAN
    ));
}

#[test]
fn permission_gate_enforces_uuid_distance_global_and_nearby_music() {
    let owner = Uuid::from_u128(1);
    let stranger = Uuid::from_u128(2);
    let owners: HashSet<Uuid> = [owner].into_iter().collect();
    let globals: HashSet<String> = ["come".to_owned()].into_iter().collect();

    let mut checker = PermissionChecker::new(owners, globals, true, 16.0, false, false, true)
        .with_rate_limit(Duration::from_millis(500));

    let t0 = Instant::now();
    let bot_pos = WorldPos {
        x: 0.0,
        y: 64.0,
        z: 0.0,
    };
    let near_pos = WorldPos {
        x: 5.0,
        y: 64.0,
        z: 0.0,
    };
    let far_pos = WorldPos {
        x: 50.0,
        y: 64.0,
        z: 0.0,
    };

    // Owner within range -> allowed for safe command
    assert_eq!(
        checker.check_at(
            CommandGateInput {
                sender_uuid: owner,
                command_name: "stop",
                is_music_command: true,
                is_unsafe_offline_command: false,
                bot_dim: Some("minecraft:overworld"),
                bot_pos: Some(bot_pos),
                sender_dim: Some("minecraft:overworld"),
                sender_pos: Some(near_pos),
            },
            t0
        ),
        GateDecision::Allowed
    );

    // Rate limit
    assert_eq!(
        checker.check_at(
            CommandGateInput {
                sender_uuid: owner,
                command_name: "stop",
                is_music_command: true,
                is_unsafe_offline_command: false,
                bot_dim: Some("minecraft:overworld"),
                bot_pos: Some(bot_pos),
                sender_dim: Some("minecraft:overworld"),
                sender_pos: Some(near_pos),
            },
            t0 + Duration::from_millis(100)
        ),
        GateDecision::DeniedRateLimited
    );

    // Missing sender entity -> fail-closed
    assert_eq!(
        checker.check_at(
            CommandGateInput {
                sender_uuid: owner,
                command_name: "stop",
                is_music_command: true,
                is_unsafe_offline_command: false,
                bot_dim: Some("minecraft:overworld"),
                bot_pos: Some(bot_pos),
                sender_dim: None,
                sender_pos: None,
            },
            t0 + Duration::from_secs(1)
        ),
        GateDecision::DeniedLocationUnavailable
    );

    // Owner far away for non-global command -> denied
    assert_eq!(
        checker.check_at(
            CommandGateInput {
                sender_uuid: owner,
                command_name: "stop",
                is_music_command: true,
                is_unsafe_offline_command: false,
                bot_dim: Some("minecraft:overworld"),
                bot_pos: Some(bot_pos),
                sender_dim: Some("minecraft:overworld"),
                sender_pos: Some(far_pos),
            },
            t0 + Duration::from_secs(2)
        ),
        GateDecision::DeniedOutOfRange
    );

    // Owner global command bypasses distance, still blocked in offline mode if unsafe
    assert_eq!(
        checker.check_at(
            CommandGateInput {
                sender_uuid: owner,
                command_name: "come",
                is_music_command: false,
                is_unsafe_offline_command: true,
                bot_dim: Some("minecraft:overworld"),
                bot_pos: Some(bot_pos),
                sender_dim: None,
                sender_pos: None,
            },
            t0 + Duration::from_secs(3)
        ),
        GateDecision::DeniedUnsafeOffline
    );

    // Non-owner always denied when allow_nearby_music_commands = false
    assert_eq!(
        checker.check_at(
            CommandGateInput {
                sender_uuid: stranger,
                command_name: "play",
                is_music_command: true,
                is_unsafe_offline_command: false,
                bot_dim: Some("minecraft:overworld"),
                bot_pos: Some(bot_pos),
                sender_dim: Some("minecraft:overworld"),
                sender_pos: Some(near_pos),
            },
            t0 + Duration::from_secs(4)
        ),
        GateDecision::DeniedUnauthorized
    );

    // With allow_nearby_music_commands = true, stranger can run music nearby, NOT quit/join/come.
    let mut nearby_checker = PermissionChecker::new(
        [owner].into_iter().collect(),
        ["come".to_owned()].into_iter().collect(),
        true,
        16.0,
        true,
        false,
        false,
    );
    assert_eq!(
        nearby_checker.check_at(
            CommandGateInput {
                sender_uuid: stranger,
                command_name: "play",
                is_music_command: true,
                is_unsafe_offline_command: false,
                bot_dim: Some("minecraft:overworld"),
                bot_pos: Some(bot_pos),
                sender_dim: Some("minecraft:overworld"),
                sender_pos: Some(near_pos),
            },
            t0
        ),
        GateDecision::Allowed
    );
    assert_eq!(
        nearby_checker.check_at(
            CommandGateInput {
                sender_uuid: stranger,
                command_name: "come",
                is_music_command: false,
                is_unsafe_offline_command: true,
                bot_dim: Some("minecraft:overworld"),
                bot_pos: Some(bot_pos),
                sender_dim: None,
                sender_pos: None,
            },
            t0 + Duration::from_secs(2)
        ),
        GateDecision::DeniedUnauthorized
    );
}

#[test]
fn command_parser_rejects_ai_and_slash_say() {
    assert_eq!(
        parse_command("!", "!play song.mp3"),
        Some(BotParsedCommand::Play("song.mp3".to_owned()))
    );
    assert_eq!(
        parse_command("!", "!vol 75"),
        Some(BotParsedCommand::Vol(75))
    );
    assert_eq!(parse_command("!", "!vol 101"), None);
    assert_eq!(
        parse_command("!", "!goto 10 64 -5"),
        Some(BotParsedCommand::Goto {
            x: 10,
            y: 64,
            z: -5
        })
    );
    assert_eq!(
        parse_command("!", "!join lounge secret"),
        Some(BotParsedCommand::Join {
            group: "lounge".to_owned(),
            password: Some("secret".to_owned())
        })
    );
    // Reject slash injection via !say
    assert_eq!(parse_command("!", "!say /op evil"), None);
    assert_eq!(
        parse_command("!", "!say halo dunia"),
        Some(BotParsedCommand::Say("halo dunia".to_owned()))
    );
    // Reject AI / disabled / unknown commands
    assert_eq!(parse_command("!", "!ask halo"), None);
    assert_eq!(parse_command("!", "!tts hello"), None);
    assert_eq!(parse_command("!", "!chat apa kabar"), None);
    assert_eq!(parse_command("!", "halo"), None);
    assert_eq!(
        parse_command("!", "!loop"),
        Some(BotParsedCommand::Loop(None))
    );
    assert_eq!(
        parse_command("!", "!loop track"),
        Some(BotParsedCommand::Loop(Some(LoopMode::Track)))
    );
    assert_eq!(
        parse_command("!", "!loop queue"),
        Some(BotParsedCommand::Loop(Some(LoopMode::Queue)))
    );
    assert_eq!(
        parse_command("!", "!loop off"),
        Some(BotParsedCommand::Loop(Some(LoopMode::Off)))
    );
    assert_eq!(parse_command("!", "!loop invalid"), None);
    assert!(!BotParsedCommand::Loop(None).is_music_command());
}

#[test]
fn parse_plugin_whisper_formats() {
    assert_eq!(
        parse_plugin_whisper(" ✉ [Mahasiswa] Daichi_keii → ᴍᴇ • !help"),
        Some(("Daichi_keii".to_owned(), "!help".to_owned()))
    );
    assert_eq!(
        parse_plugin_whisper("Daichi_keii -> me: !play song.mp3"),
        Some(("Daichi_keii".to_owned(), "!play song.mp3".to_owned()))
    );
    assert_eq!(
        parse_plugin_whisper("Daichi_keii whispers: !status"),
        Some(("Daichi_keii".to_owned(), "!status".to_owned()))
    );
    assert_eq!(parse_plugin_whisper("ordinary chat message"), None);
    assert_eq!(parse_plugin_whisper("bad!name → ᴍᴇ • !help"), None);
}

#[test]
fn path_traversal_is_blocked() {
    let dir = std::env::temp_dir();
    assert!(resolve_track_path(&dir, "../etc/passwd").is_err());
    assert!(resolve_track_path(&dir, "/etc/passwd").is_err());
    assert!(resolve_track_path(&dir, "").is_err());
    assert!(resolve_track_path(&dir, "song\0.mp3").is_err());
    assert!(resolve_track_path(&dir, "./song.mp3").is_err());
}

#[test]
fn config_validation_rejects_invalid_values() {
    let valid = r#"
active = "lokal"
music_dir = "./music"
owners = ["00000000-0000-0000-0000-000000000000"]
[servers.lokal]
address = "127.0.0.1:25565"
auth = "offline"
username = "JukeBot"
voice = true
"#;
    assert!(AppConfig::from_toml_str(valid).is_ok());

    let bad_dist = valid.replace(
        "active = \"lokal\"",
        "active = \"lokal\"\ncommand_max_distance = 0.0",
    );
    assert!(AppConfig::from_toml_str(&bad_dist).is_err());

    let bad_vol = valid.replace(
        "active = \"lokal\"",
        "active = \"lokal\"\ndefault_volume = 101",
    );
    assert!(AppConfig::from_toml_str(&bad_vol).is_err());

    let bad_global = valid.replace(
        "active = \"lokal\"",
        "active = \"lokal\"\nowner_global_commands = [\"ask\"]",
    );
    assert!(AppConfig::from_toml_str(&bad_global).is_err());

    let missing_active = valid.replace("active = \"lokal\"", "active = \"hilang\"");
    assert!(AppConfig::from_toml_str(&missing_active).is_err());
}

#[test]
fn reconnect_backoff_and_permanent_disconnect() {
    assert_eq!(reconnect_backoff_duration(0), Duration::from_secs(5));
    assert_eq!(reconnect_backoff_duration(1), Duration::from_secs(10));
    assert_eq!(reconnect_backoff_duration(2), Duration::from_secs(20));
    assert_eq!(reconnect_backoff_duration(10), Duration::from_secs(300));
    assert!(is_permanent_disconnect_reason(
        "You are banned from this server!"
    ));
    assert!(is_permanent_disconnect_reason(
        "You are not white-listed on this server"
    ));
    assert!(!is_permanent_disconnect_reason("Server restarting"));
}

#[test]
fn auth_plugin_config_and_debug_redaction() {
    let valid_auth = r#"
active = "lokal"
music_dir = "./music"
owners = ["00000000-0000-0000-0000-000000000000"]
[servers.lokal]
address = "127.0.0.1:25565"
auth = "offline"
username = "JukeBot"
voice = true
[servers.lokal.auth_plugin]
enabled = true
password = "super-secret-password"
"#;
    let cfg = AppConfig::from_toml_str(valid_auth).expect("valid auth_plugin config");
    let dbg = format!("{cfg:?}");
    assert!(!dbg.contains("super-secret-password"));
    assert!(dbg.contains("<redacted>"));

    let missing_pw = valid_auth.replace("password = \"super-secret-password\"", "");
    assert!(AppConfig::from_toml_str(&missing_pw).is_err());

    let bad_cmd = valid_auth.replace(
        "password = \"super-secret-password\"",
        "password = \"secret\"\nlogin_command = \"login no_slash\"",
    );
    assert!(AppConfig::from_toml_str(&bad_cmd).is_err());
}

#[test]
fn auth_plugin_handler_login_register_spoof_protection_and_cooldown() {
    let cfg = ServerAuthConfig {
        enabled: true,
        password_env: None,
        password: Some("rahasia123".to_owned()),
        max_attempts: 2,
        cooldown_ms: 5000,
        send_on_spawn: false,
        ..ServerAuthConfig::default()
    };
    let mut handler = AuthPluginHandler::new(cfg);
    let t0 = Instant::now();

    // Player chat (is_system_message = false) must NEVER trigger login/register.
    assert_eq!(
        handler.on_chat_message("Please /register <password> <password>", false, t0),
        AuthPluginAction::None
    );

    // Server register prompt triggers /register with redacted Debug output.
    match handler.on_chat_message(
        "Silakan register menggunakan /register <password>",
        true,
        t0,
    ) {
        AuthPluginAction::SendCommand { kind, command, .. } => {
            assert_eq!(kind, AuthPluginKind::Register);
            assert_eq!(command.expose(), "/register rahasia123 rahasia123");
            assert!(!format!("{command:?}").contains("rahasia123"));
        }
        other => panic!("expected Register command, got {other:?}"),
    }

    // Cooldown prevents immediate retry of the same kind.
    assert_eq!(
        handler.on_chat_message(
            "Silakan register menggunakan /register <password>",
            true,
            t0 + Duration::from_secs(1)
        ),
        AuthPluginAction::None
    );

    // Switching kind (e.g. server clarifies /login after /register) is not blocked by cooldown.
    match handler.on_chat_message(
        "Please login using /login <password>",
        true,
        t0 + Duration::from_secs(6),
    ) {
        AuthPluginAction::SendCommand { kind, command, .. } => {
            assert_eq!(kind, AuthPluginKind::Login);
            assert_eq!(command.expose(), "/login rahasia123");
        }
        other => panic!("expected Login command, got {other:?}"),
    }

    // Max attempts reached -> fails cleanly.
    assert!(matches!(
        handler.on_chat_message(
            "Please login using /login <password>",
            true,
            t0 + Duration::from_secs(15),
        ),
        AuthPluginAction::Failed(_)
    ));
    assert_eq!(handler.status(), AuthPluginStatus::Failed);

    // Re-spawn resets state and allows success detection.
    assert_eq!(
        handler.on_spawn(t0 + Duration::from_secs(20)),
        AuthPluginAction::None
    );
    assert_eq!(handler.status(), AuthPluginStatus::Pending);
    assert_eq!(
        handler.on_chat_message(
            "Successfully logged in!",
            true,
            t0 + Duration::from_secs(21)
        ),
        AuthPluginAction::Authenticated
    );
    assert!(handler.is_authenticated());
}
