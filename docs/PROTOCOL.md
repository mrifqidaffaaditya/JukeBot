# Dokumentasi Protokol & API Terverifikasi — JukeBot

Dokumen ini mencatat hasil verifikasi **langsung dari source code** pada commit yang di-pin (Milestone 0), sesuai instruksi PRD bagian 0.3 dan 3.

> **Catatan lisensi:** Simple Voice Chat (SVC) berstatus *All Rights Reserved*. Dokumen dan implementasi JukeBot hanya mempelajari spesifikasi protokol jaringan (format wire, ID paket, urutan field) dan tidak menyalin kode Java SVC.

## 1. Versi & Commit yang Di-pin

| Komponen | Repository | Branch / Versi | Commit Hash |
|---|---|---|---|
| Azalea | `https://github.com/azalea-rs/azalea` | `main` (`0.18.0+mc26.4.1`, Rust `nightly`, Edition `2024`) | `6b579420f5e1c49ba507365bc11d8985aef2e0a6` |
| Simple Voice Chat (SVC) | `https://github.com/henkelmax/simple-voice-chat` | `2.6.x/26.4` (`voicechat_compatibility_version=20`) | `e764d240d23680247b50ae8797f45ede1ccc737d` |

## 2. Protokol Simple Voice Chat v20 (2.6.x/26.4)

### 2.1 Handshake TCP (Minecraft Custom Payload)

Sumber:
- `common/src/main/java/de/maxhenkel/voicechat/net/RequestSecretPacket.java`
- `common/src/main/java/de/maxhenkel/voicechat/net/SecretPacket.java`
- `common/src/main/java/de/maxhenkel/voicechat/net/JoinGroupPacket.java`
- `common/src/main/java/de/maxhenkel/voicechat/net/LeaveGroupPacket.java`
- `common/src/main/java/de/maxhenkel/voicechat/net/AddGroupPacket.java`
- `common/src/main/java/de/maxhenkel/voicechat/net/RemoveGroupPacket.java`
- `common/src/main/java/de/maxhenkel/voicechat/net/JoinedGroupPacket.java`
- `common/src/main/java/de/maxhenkel/voicechat/voice/common/ClientGroup.java`
- `common/src/main/java/de/maxhenkel/voicechat/plugins/impl/GroupImpl.java`
- `gradle.properties` (`voicechat_compatibility_version=20`)

1. **Register channel (`minecraft:register`)**: string UTF-8 dipisahkan NUL (`\0`) berisi daftar channel yang didengarkan klien, minimal:
   - `voicechat:secret`
   - `voicechat:add_group`
   - `voicechat:remove_group`
   - `voicechat:joined_group`
2. **`voicechat:request_secret`** (Client → Server):
   - `compatibility_version`: `i32` big-endian = `20`.
3. **`voicechat:secret`** (Server → Client):
   - `secret`: `16 byte` (kunci AES-128-GCM)
   - `server_port`: `i32` big-endian
   - `player_uuid`: `UUID` (16 byte big-endian)
   - `codec`: `u8` (`0` = VOIP, `1` = AUDIO, `2` = RESTRICTED_LOWDELAY)
   - `mtu_size`: `i32` big-endian
   - `voice_chat_distance`: `f64` big-endian
   - `keep_alive`: `i32` big-endian (ms)
   - `groups_enabled`: `bool` (1 byte)
   - `voice_host`: `VarInt-len UTF-8 string` (max 32767; kosong = gunakan host server Minecraft)
   - `allow_recording`: `bool` (1 byte)
4. **`voicechat:set_group`** (Client → Server, *bukan* `join_group`):
   - `group_id`: `UUID` (16 byte)
   - `has_password`: `bool` (1 byte)
   - Jika `has_password == true`: `password` (`VarInt-len UTF-8 string`, max 512)
5. **`voicechat:leave_group`** (Client → Server):
   - Payload kosong (0 byte).
6. **`voicechat:add_group`** (Server → Client):
   - `ClientGroup`:
     - `id`: `UUID` (16 byte)
     - `name`: `VarInt-len UTF-8 string` (max 512)
     - `has_password`: `bool`
     - `persistent`: `bool`
     - `hidden`: `bool`
     - `type`: `i16` big-endian (`0` = `NORMAL`, `1` = `OPEN`, `2` = `ISOLATED`)
7. **`voicechat:remove_group`** (Server → Client):
   - `group_id`: `UUID` (16 byte)
8. **`voicechat:joined_group`** (Server → Client):
   - `has_group`: `bool`
   - Jika `has_group == true`: `group_id`: `UUID` (16 byte)
   - `wrong_password`: `bool`

### 2.2 Framing & Kriptografi UDP

Sumber:
- `common/src/main/java/de/maxhenkel/voicechat/voice/common/NetworkMessage.java`
- `common/src/main/java/de/maxhenkel/voicechat/voice/common/Secret.java`
- `common/src/main/java/de/maxhenkel/voicechat/voice/common/Utils.java` (`MAX_VOICE_CHAT_PACKET_SIZE = 2048`)
- `common/src/main/java/de/maxhenkel/voicechat/voice/common/AudioUtils.java` (`SAMPLE_RATE = 48000`, `FRAME_SIZE = 960`, `MAX_OPUS_PAYLOAD_SIZE = 1275`)

- **Cipher:** `AES-128-GCM` (`AES/GCM/NoPadding`), IV/nonce acak 12 byte, tag autentikasi 128 bit (16 byte di akhir ciphertext).
- **Encrypted payload:** `IV (12 byte) || ciphertext || tag (16 byte)`.
- **Datagram Client → Server:**
  - `0xFF` (1 byte magic)
  - `player_uuid` (16 byte big-endian)
  - `VarInt` panjang `encrypted_payload` (max 2048)
  - `encrypted_payload`
- **Datagram Server → Client:**
  - `0xFF` (1 byte magic)
  - `VarInt` panjang `encrypted_payload` (max 2048)
  - `encrypted_payload`
- **Plaintext internal:** `packet_id (1 byte) || packet_body`.

### 2.3 Registry Paket UDP

| ID | Paket | Arah | Body (setelah ID byte) |
|---|---|---|---|
| `0x01` | `MicPacket` | C → S | `VarInt len + opus_bytes (max 1275)`, `i64 sequence_number`, `bool whispering` |
| `0x02` | `PlayerSoundPacket` | S → C | Audio masuk pemain lain — **langsung dibuang tanpa decode/rekan/AI** |
| `0x03` | `GroupSoundPacket` | S → C | Audio grup masuk — **langsung dibuang tanpa decode/rekam/AI** |
| `0x04` | `LocationSoundPacket` | S → C | Audio lokasi masuk — **langsung dibuang tanpa decode/rekam/AI** |
| `0x05` | `AuthenticatePacket` | C → S | `UUID player_uuid`, `16-byte secret` |
| `0x06` | `AuthenticateAckPacket` | S → C | Kosong |
| `0x07` | `PingPacket` | S ↔ C | `UUID id`, `i64 timestamp` (balas persis untuk latency check) |
| `0x08` | `KeepAlivePacket` | S ↔ C | Kosong (balas segera agar tidak timeout) |
| `0x09` | `ConnectionCheckPacket` | C → S | Kosong |
| `0x0A` | `ConnectionCheckAckPacket` | S → C | Kosong |

### 2.4 Mekanisme Distribusi Proximity & Interaksi Grup

Sumber: `common/src/main/java/de/maxhenkel/voicechat/voice/server/Server.java` (`onMicPacket`, `processMicPacket`, `processGroupPacket`, `processProximityPacket`).

- Saat bot **tidak berada di grup** (default):
  - Bot mengirim satu stream `MicPacket` (`whispering = false`, data Opus 48 kHz mono frame 20 ms / 960 sampel).
  - Server SVC memanggil `processProximityPacket`, membungkusnya menjadi `PlayerSoundPacket` dengan `distance = voiceChatDistance` (default jarak suara server), lalu memancarkannya ke semua pemain di `level()` (dimensi) yang sama dalam jangkauan `getBroadcastRange(distance)`.
  - Jika `whispering = true`, jarak memakai `whisperDistance`. JukeBot selalu memakai `whispering = false` untuk pemutaran musik proximity.
  - Atenuasi jarak dan posisi 3D ditangani oleh klien penerima berdasarkan posisi entitas bot di dunia game.
- Saat bot **berada di grup** (`!join <grup> [password]`):
  - Server SVC memanggil `processGroupPacket` → mengirim `GroupSoundPacket` ke anggota grup lain.
  - **Jika tipe grup `OPEN` (1):** server **juga** memanggil `processProximityPacket` sehingga pemain di sekitar bot tetap mendengar secara proximity.
  - **Jika tipe grup `NORMAL` (0) atau `ISOLATED` (2):** server **hanya** mengirim ke anggota grup (tidak ada broadcast proximity).
  - Setelah `!leave`, bot kembali ke mode `Proximity` di sekitar posisi entitas bot.
- **End-of-stream:** mengirim `MicPacket` dengan payload `data = []` (panjang 0) dan `sequence_number` berikutnya menandai akhir transmisi.
- **Transmit-only:** setiap paket `0x02`, `0x03`, `0x04` yang diterima dari server dikenali dari byte ID setelah dekripsi lalu langsung dibuang tanpa decoding Opus, buffering, penyimpanan, maupun pemrosesan AI.

## 3. API Azalea yang Diverifikasi (0.18.0+mc26.4.1)

Sumber commit: `6b579420f5e1c49ba507365bc11d8985aef2e0a6`.

| Kebutuhan | API Azalea | File Sumber |
|---|---|---|
| Custom Payload S→C (Game) | `azalea_protocol::packets::game::ClientboundCustomPayload { identifier: Identifier, data: UnsizedByteArray }` | `azalea-protocol/src/packets/game/c_custom_payload.rs` |
| Custom Payload C→S (Game) | `azalea_protocol::packets::game::ServerboundCustomPayload { identifier: Identifier, data: UnsizedByteArray }` (re-export dari `common`) | `azalea-protocol/src/packets/common/s_custom_payload.rs` |
| Kirim paket | `Client::write_packet(&self, packet: impl Packet<ServerboundGamePacket>)` | `azalea/src/client_impl/mod.rs:252` |
| Event paket masuk | `Event::Packet(Arc<ClientboundGamePacket>)` (memerlukan feature `packet-event`) | `azalea/src/events.rs` |
| Event chat & whisper | `ChatPacket::sender_uuid(&self) -> Option<Uuid>`, `sender() -> Option<String>`, `content() -> String`, `is_whisper() -> bool` | `azalea-client/src/plugins/client_chat/mod.rs` |
| Posisi & dimensi bot | `client.position() -> AzaleaResult<Vec3>`, `client.world_name() -> AzaleaResult<WorldName>` | `azalea/src/entity_ref/shared_impls.rs` |
| Lookup entitas pemain | `client.entity_by_uuid(uuid: Uuid) -> Option<EntityRef>` | `azalea/src/client_impl/mod.rs:503` |
| Posisi & dimensi pemain | `entity_ref.position() -> AzaleaResult<Vec3>`, `entity_ref.world_name() -> AzaleaResult<WorldName>` | `azalea/src/entity_ref/shared_impls.rs` |
| Catatan tracking range | `entity_by_uuid` mengembalikan `None` jika pemain di luar render/tracking distance, *vanish*, atau beda dimensi. Gerbang perintah memperlakukannya sebagai **fail-closed** (ditolak). | `azalea/src/client_impl/mod.rs:499` |
| Kirim chat | `client.chat(content: impl Into<String>)` | `azalea/src/client_impl/chat.rs:45` |
| Pathfinder | `PathfinderClientExt::goto(goal)`, `stop_pathfinding()`, `BlockPosGoal`, `RadiusGoal` | `azalea/src/pathfinder/mod.rs`, `goals.rs` |
| Reconnect | `ClientBuilder::new().reconnect_after(delay)` | `azalea/src/builder.rs:161` |
| Toolchain | Rust `nightly`, Edition `2024` | `rust-toolchain.toml`, `Cargo.toml` |
