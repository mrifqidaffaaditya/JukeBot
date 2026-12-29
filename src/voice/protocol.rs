use thiserror::Error;
use uuid::Uuid;

use crate::voice::crypto::{self, CryptoError, SECRET_LEN};

/// Simple Voice Chat compatibility version verified from `2.6.x/26.4` (`gradle.properties`).
pub const COMPATIBILITY_VERSION_20: i32 = 20;

/// Datagram magic byte (`0b11111111`).
pub const MAGIC_BYTE: u8 = 0xFF;

/// Maximum encrypted UDP payload size (`Utils.MAX_VOICE_CHAT_PACKET_SIZE`).
pub const MAX_VOICE_CHAT_PACKET_SIZE: usize = 2048;

/// Maximum Opus payload size (`AudioUtils.MAX_OPUS_PAYLOAD_SIZE`).
pub const MAX_OPUS_PAYLOAD_SIZE: usize = 1275;

/// Audio format constants (`AudioUtils`).
pub const SAMPLE_RATE: u32 = 48_000;
pub const FRAME_SIZE: usize = 960; // 20 ms at 48 kHz mono

/// Minecraft custom payload channel names verified from `de.maxhenkel.voicechat.net.*`.
pub const CH_REGISTER: &str = "minecraft:register";
pub const CH_REQUEST_SECRET: &str = "voicechat:request_secret";
pub const CH_SECRET: &str = "voicechat:secret";
pub const CH_SET_GROUP: &str = "voicechat:set_group";
pub const CH_LEAVE_GROUP: &str = "voicechat:leave_group";
pub const CH_ADD_GROUP: &str = "voicechat:add_group";
pub const CH_REMOVE_GROUP: &str = "voicechat:remove_group";
pub const CH_JOINED_GROUP: &str = "voicechat:joined_group";

/// UDP packet type IDs verified from `NetworkMessage.java`.
pub const PKT_MIC: u8 = 0x01;
pub const PKT_PLAYER_SOUND: u8 = 0x02;
pub const PKT_GROUP_SOUND: u8 = 0x03;
pub const PKT_LOCATION_SOUND: u8 = 0x04;
pub const PKT_AUTHENTICATE: u8 = 0x05;
pub const PKT_AUTHENTICATE_ACK: u8 = 0x06;
pub const PKT_PING: u8 = 0x07;
pub const PKT_KEEP_ALIVE: u8 = 0x08;
pub const PKT_CONNECTION_CHECK: u8 = 0x09;
pub const PKT_CONNECTION_CHECK_ACK: u8 = 0x0A;

const MAX_STRING_BYTES: usize = 32_767;
const MAX_PASSWORD_CHARS: usize = 512;

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("data terpotong atau tidak cukup panjang")]
    UnexpectedEof,
    #[error("VarInt terlalu panjang atau tidak valid")]
    InvalidVarInt,
    #[error("magic byte tidak valid: {0:#04x}")]
    InvalidMagic(u8),
    #[error("panjang payload melebihi batas maksimum ({len} > {max})")]
    PayloadTooLarge { len: usize, max: usize },
    #[error("string UTF-8 tidak valid")]
    InvalidUtf8,
    #[error("ID paket UDP tidak dikenal: {0:#04x}")]
    UnknownPacketId(u8),
    #[error("nilai boolean tidak valid: {0}")]
    InvalidBool(u8),
    #[error("codec SVC tidak dikenal: {0}")]
    InvalidCodec(u8),
    #[error("error kripto: {0}")]
    Crypto(#[from] CryptoError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SvcCodec {
    Voip,
    Audio,
    RestrictedLowdelay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupType {
    Normal,
    Open,
    Isolated,
}

impl GroupType {
    pub fn from_wire(v: i16) -> Self {
        match v {
            1 => Self::Open,
            2 => Self::Isolated,
            _ => Self::Normal,
        }
    }

    pub fn as_label(self) -> &'static str {
        match self {
            Self::Normal => "normal (group-only)",
            Self::Open => "open (group + proximity)",
            Self::Isolated => "isolated (group-only)",
        }
    }
}

#[derive(Clone)]
pub struct SecretPayload {
    pub secret: [u8; SECRET_LEN],
    pub server_port: i32,
    pub player_uuid: Uuid,
    pub codec: SvcCodec,
    pub mtu_size: i32,
    pub voice_chat_distance: f64,
    pub keep_alive_ms: i32,
    pub groups_enabled: bool,
    pub voice_host: String,
    pub allow_recording: bool,
}

impl std::fmt::Debug for SecretPayload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SecretPayload")
            .field("secret", &"<redacted>")
            .field("server_port", &self.server_port)
            .field("player_uuid", &self.player_uuid)
            .field("codec", &self.codec)
            .field("mtu_size", &self.mtu_size)
            .field("voice_chat_distance", &self.voice_chat_distance)
            .field("keep_alive_ms", &self.keep_alive_ms)
            .field("groups_enabled", &self.groups_enabled)
            .field("voice_host", &self.voice_host)
            .field("allow_recording", &self.allow_recording)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientGroup {
    pub id: Uuid,
    pub name: String,
    pub has_password: bool,
    pub persistent: bool,
    pub hidden: bool,
    pub group_type: GroupType,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinedGroupPayload {
    pub group_id: Option<Uuid>,
    pub wrong_password: bool,
}

/// Outgoing UDP packets sent by the bot to the SVC server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutgoingUdpPacket {
    Mic {
        data: Vec<u8>,
        sequence_number: i64,
        whispering: bool,
    },
    Authenticate {
        player_uuid: Uuid,
        secret: [u8; SECRET_LEN],
    },
    Ping {
        id: Uuid,
        timestamp: i64,
    },
    KeepAlive,
    ConnectionCheck,
}

/// Incoming UDP packets received from the SVC server.
///
/// Audio packets (`0x02`, `0x03`, `0x04`) are classified as
/// `IncomingAudioDiscarded` immediately without parsing, decoding, or storing
/// any voice samples (transmit-only, AI voice chat disabled).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IncomingUdpPacket {
    /// Incoming voice audio from another player/group/location — intentionally discarded.
    IncomingAudioDiscarded {
        packet_id: u8,
    },
    AuthenticateAck,
    Ping {
        id: Uuid,
        timestamp: i64,
    },
    KeepAlive,
    ConnectionCheckAck,
}

struct Cursor<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn read_u8(&mut self) -> Result<u8, ProtocolError> {
        let &b = self.buf.get(self.pos).ok_or(ProtocolError::UnexpectedEof)?;
        self.pos += 1;
        Ok(b)
    }

    fn read_bool(&mut self) -> Result<bool, ProtocolError> {
        match self.read_u8()? {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(ProtocolError::InvalidBool(other)),
        }
    }

    fn read_exact<const N: usize>(&mut self) -> Result<[u8; N], ProtocolError> {
        let end = self
            .pos
            .checked_add(N)
            .ok_or(ProtocolError::UnexpectedEof)?;
        let slice = self
            .buf
            .get(self.pos..end)
            .ok_or(ProtocolError::UnexpectedEof)?;
        self.pos = end;
        let mut out = [0u8; N];
        out.copy_from_slice(slice);
        Ok(out)
    }

    fn read_slice(&mut self, len: usize) -> Result<&'a [u8], ProtocolError> {
        let end = self
            .pos
            .checked_add(len)
            .ok_or(ProtocolError::UnexpectedEof)?;
        let slice = self
            .buf
            .get(self.pos..end)
            .ok_or(ProtocolError::UnexpectedEof)?;
        self.pos = end;
        Ok(slice)
    }

    fn read_i16(&mut self) -> Result<i16, ProtocolError> {
        Ok(i16::from_be_bytes(self.read_exact::<2>()?))
    }

    fn read_i32(&mut self) -> Result<i32, ProtocolError> {
        Ok(i32::from_be_bytes(self.read_exact::<4>()?))
    }

    fn read_i64(&mut self) -> Result<i64, ProtocolError> {
        Ok(i64::from_be_bytes(self.read_exact::<8>()?))
    }

    fn read_f64(&mut self) -> Result<f64, ProtocolError> {
        Ok(f64::from_be_bytes(self.read_exact::<8>()?))
    }

    fn read_uuid(&mut self) -> Result<Uuid, ProtocolError> {
        Ok(Uuid::from_bytes(self.read_exact::<16>()?))
    }

    fn read_varint(&mut self) -> Result<u32, ProtocolError> {
        let mut num_read = 0u32;
        let mut result = 0u32;
        loop {
            if num_read >= 5 {
                return Err(ProtocolError::InvalidVarInt);
            }
            let byte = self.read_u8()?;
            let value = (byte & 0x7F) as u32;
            result |= value << (7 * num_read);
            num_read += 1;
            if (byte & 0x80) == 0 {
                return Ok(result);
            }
        }
    }

    fn read_byte_array(&mut self, max_len: usize) -> Result<&'a [u8], ProtocolError> {
        let len = self.read_varint()? as usize;
        if len > max_len {
            return Err(ProtocolError::PayloadTooLarge { len, max: max_len });
        }
        self.read_slice(len)
    }

    fn read_utf(&mut self, max_bytes: usize) -> Result<String, ProtocolError> {
        let bytes = self.read_byte_array(max_bytes)?;
        let s = std::str::from_utf8(bytes).map_err(|_| ProtocolError::InvalidUtf8)?;
        Ok(s.to_owned())
    }
}

pub fn write_varint(out: &mut Vec<u8>, mut value: u32) {
    loop {
        let byte = (value & 0x7F) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

pub fn read_varint(input: &[u8]) -> Result<(u32, usize), ProtocolError> {
    let mut cur = Cursor::new(input);
    let v = cur.read_varint()?;
    Ok((v, cur.pos))
}

fn write_utf(out: &mut Vec<u8>, s: &str) -> Result<(), ProtocolError> {
    let len = s.len();
    if len > MAX_STRING_BYTES {
        return Err(ProtocolError::PayloadTooLarge {
            len,
            max: MAX_STRING_BYTES,
        });
    }
    write_varint(out, len as u32);
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

// --- TCP Custom Payloads ---

pub fn encode_register_payload(channels: &[&str]) -> Vec<u8> {
    channels.join("\0").into_bytes()
}

pub fn encode_request_secret_payload(compatibility_version: i32) -> Vec<u8> {
    compatibility_version.to_be_bytes().to_vec()
}

pub fn parse_secret_payload(bytes: &[u8]) -> Result<SecretPayload, ProtocolError> {
    let mut cur = Cursor::new(bytes);
    let secret = cur.read_exact::<SECRET_LEN>()?;
    let server_port = cur.read_i32()?;
    let player_uuid = cur.read_uuid()?;
    let codec = match cur.read_u8()? {
        0 => SvcCodec::Voip,
        1 => SvcCodec::Audio,
        2 => SvcCodec::RestrictedLowdelay,
        other => return Err(ProtocolError::InvalidCodec(other)),
    };
    let mtu_size = cur.read_i32()?;
    let voice_chat_distance = cur.read_f64()?;
    let keep_alive_ms = cur.read_i32()?;
    let groups_enabled = cur.read_bool()?;
    let voice_host = cur.read_utf(MAX_STRING_BYTES)?;
    let allow_recording = cur.read_bool()?;
    Ok(SecretPayload {
        secret,
        server_port,
        player_uuid,
        codec,
        mtu_size,
        voice_chat_distance,
        keep_alive_ms,
        groups_enabled,
        voice_host,
        allow_recording,
    })
}

pub fn encode_join_group_payload(
    group_id: Uuid,
    password: Option<&str>,
) -> Result<Vec<u8>, ProtocolError> {
    let mut out = Vec::with_capacity(32);
    out.extend_from_slice(group_id.as_bytes());
    match password {
        Some(pw) => {
            if pw.chars().count() > MAX_PASSWORD_CHARS {
                return Err(ProtocolError::PayloadTooLarge {
                    len: pw.len(),
                    max: MAX_PASSWORD_CHARS * 4,
                });
            }
            out.push(1);
            write_utf(&mut out, pw)?;
        }
        None => {
            out.push(0);
        }
    }
    Ok(out)
}

pub fn parse_add_group_payload(bytes: &[u8]) -> Result<ClientGroup, ProtocolError> {
    let mut cur = Cursor::new(bytes);
    let id = cur.read_uuid()?;
    let name = cur.read_utf(MAX_PASSWORD_CHARS * 4)?;
    let has_password = cur.read_bool()?;
    let persistent = cur.read_bool()?;
    let hidden = cur.read_bool()?;
    let group_type = GroupType::from_wire(cur.read_i16()?);
    Ok(ClientGroup {
        id,
        name,
        has_password,
        persistent,
        hidden,
        group_type,
    })
}

pub fn parse_remove_group_payload(bytes: &[u8]) -> Result<Uuid, ProtocolError> {
    let mut cur = Cursor::new(bytes);
    cur.read_uuid()
}

pub fn parse_joined_group_payload(bytes: &[u8]) -> Result<JoinedGroupPayload, ProtocolError> {
    let mut cur = Cursor::new(bytes);
    let has_group = cur.read_bool()?;
    let group_id = if has_group {
        Some(cur.read_uuid()?)
    } else {
        None
    };
    let wrong_password = cur.read_bool()?;
    Ok(JoinedGroupPayload {
        group_id,
        wrong_password,
    })
}

// --- UDP Packet Encode / Decode ---

pub fn encode_outgoing_plaintext(pkt: &OutgoingUdpPacket) -> Result<Vec<u8>, ProtocolError> {
    let mut out = Vec::with_capacity(32);
    match pkt {
        OutgoingUdpPacket::Mic {
            data,
            sequence_number,
            whispering,
        } => {
            if data.len() > MAX_OPUS_PAYLOAD_SIZE {
                return Err(ProtocolError::PayloadTooLarge {
                    len: data.len(),
                    max: MAX_OPUS_PAYLOAD_SIZE,
                });
            }
            out.push(PKT_MIC);
            write_varint(&mut out, data.len() as u32);
            out.extend_from_slice(data);
            out.extend_from_slice(&sequence_number.to_be_bytes());
            out.push(u8::from(*whispering));
        }
        OutgoingUdpPacket::Authenticate {
            player_uuid,
            secret,
        } => {
            out.push(PKT_AUTHENTICATE);
            out.extend_from_slice(player_uuid.as_bytes());
            out.extend_from_slice(secret);
        }
        OutgoingUdpPacket::Ping { id, timestamp } => {
            out.push(PKT_PING);
            out.extend_from_slice(id.as_bytes());
            out.extend_from_slice(&timestamp.to_be_bytes());
        }
        OutgoingUdpPacket::KeepAlive => {
            out.push(PKT_KEEP_ALIVE);
        }
        OutgoingUdpPacket::ConnectionCheck => {
            out.push(PKT_CONNECTION_CHECK);
        }
    }
    Ok(out)
}

pub fn decode_incoming_plaintext(plain: &[u8]) -> Result<IncomingUdpPacket, ProtocolError> {
    let mut cur = Cursor::new(plain);
    let packet_id = cur.read_u8()?;
    match packet_id {
        // Transmit-only: immediately discard any incoming voice/audio packets
        // without decoding Opus, buffering, saving, or sending to any external service.
        PKT_PLAYER_SOUND | PKT_GROUP_SOUND | PKT_LOCATION_SOUND => {
            Ok(IncomingUdpPacket::IncomingAudioDiscarded { packet_id })
        }
        PKT_AUTHENTICATE_ACK => Ok(IncomingUdpPacket::AuthenticateAck),
        PKT_PING => {
            let id = cur.read_uuid()?;
            let timestamp = cur.read_i64()?;
            Ok(IncomingUdpPacket::Ping { id, timestamp })
        }
        PKT_KEEP_ALIVE => Ok(IncomingUdpPacket::KeepAlive),
        PKT_CONNECTION_CHECK_ACK => Ok(IncomingUdpPacket::ConnectionCheckAck),
        other => Err(ProtocolError::UnknownPacketId(other)),
    }
}

/// Builds a full encrypted client → server UDP datagram:
/// `0xFF || player_uuid (16) || VarInt(enc.len()) || IV (12) || ciphertext || tag (16)`.
pub fn encode_client_datagram(
    player_uuid: Uuid,
    key: &[u8; SECRET_LEN],
    packet: &OutgoingUdpPacket,
) -> Result<Vec<u8>, ProtocolError> {
    let plain = encode_outgoing_plaintext(packet)?;
    let enc = crypto::encrypt(key, &plain)?;
    if enc.len() > MAX_VOICE_CHAT_PACKET_SIZE {
        return Err(ProtocolError::PayloadTooLarge {
            len: enc.len(),
            max: MAX_VOICE_CHAT_PACKET_SIZE,
        });
    }
    let mut out = Vec::with_capacity(1 + 16 + 5 + enc.len());
    out.push(MAGIC_BYTE);
    out.extend_from_slice(player_uuid.as_bytes());
    write_varint(&mut out, enc.len() as u32);
    out.extend_from_slice(&enc);
    Ok(out)
}

/// Parses and decrypts a server → client UDP datagram:
/// `0xFF || VarInt(enc.len()) || IV (12) || ciphertext || tag (16)`.
pub fn decode_server_datagram(
    key: &[u8; SECRET_LEN],
    datagram: &[u8],
) -> Result<IncomingUdpPacket, ProtocolError> {
    let mut cur = Cursor::new(datagram);
    let magic = cur.read_u8()?;
    if magic != MAGIC_BYTE {
        return Err(ProtocolError::InvalidMagic(magic));
    }
    let enc = cur.read_byte_array(MAX_VOICE_CHAT_PACKET_SIZE)?;
    let plain = crypto::decrypt(key, enc)?;
    decode_incoming_plaintext(&plain)
}
