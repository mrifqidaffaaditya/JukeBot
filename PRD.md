# PRD: VoiceMate, Bot Musik & Perintah Minecraft dengan Simple Voice Chat (Rust)

Versi 1.2, 30 Desember 2026 (revisi dari v1.1). Nama proyek boleh diganti.

Ringkasan revisi:
- **v1.1:** Memperjelas arsitektur pemutaran musik menjadi **proximity audio bersama di sekitar posisi bot** (bukan per-player) serta **menonaktifkan seluruh fitur AI voice chat** (LLM, perintah bahasa alami, TTS, STT, perekaman/pemrosesan suara pemain lain).
- **v1.2:** Menambahkan **pembatasan jarak perintah (proximity command gate)** secara default agar perintah chat/whisper tidak bersifat global dan hanya dapat dieksekusi jika pengirim berada di dimensi yang sama serta di dalam radius `command_max_distance` dari posisi bot (*fail-closed*).

## 0. Instruksi untuk AI Agent (baca dulu)

1. Kerjakan dari repositori kosong sampai semua kriteria di bagian 9 lulus. Jangan berhenti di kerangka atau stub.
2. Kerjakan per milestone (bagian 8). Jangan lanjut sebelum gate milestone lulus. Commit tiap milestone.
3. **Jangan menebak API atau format paket.** Verifikasi dari source code/dokumentasi pada versi yang di-pin (termasuk API Azalea untuk membaca posisi & dimensi entitas pemain), lalu catat di `docs/PROTOCOL.md` beserta tautan file dan commit sumbernya.
4. Dilarang: `todo!()`, `unimplemented!()`, `unwrap()`/`expect()` di jalur runtime, test yang di-skip, atau melemahkan test agar lulus.
5. **Jangan menambahkan fitur yang dinonaktifkan/di luar lingkup:** jangan membuat modul, stub, flag konfigurasi aktif, dependensi, atau panggilan API untuk AI voice chat (LLM/TTS/STT), maupun arsitektur multiple stream musik per-player.
6. Jangan mengklaim sesuatu sudah diuji jika belum dijalankan. Sertakan output perintahnya di laporan.
7. Jika benar-benar terblokir (butuh akun, akses server, keputusan pemilik), selesaikan semua yang bisa dikerjakan, lalu laporkan hambatannya dengan jelas.
8. Simpan progres di `PROGRESS.md` agar bisa dilanjutkan sesi lain.

## 1. Tujuan

Bot ringan berbasis Rust yang join server Minecraft Java sebagai player, tersambung ke Simple Voice Chat (SVC), memutar audio/musik **secara spasial (proximity) di sekitar posisi bot** agar dapat didengar oleh semua pemain di dekat bot (tidak hanya pemutaran per-player), dan menjalankan perintah deterministik **berbasis kedekatan jarak (proximity)** dari pemiliknya **tanpa fitur AI voice chat**. Bisa dipakai di server sendiri maupun server lain **yang mengizinkan bot**.

## 2. Ruang Lingkup

**v1 wajib**
- Join server offline-mode dan online-mode (akun Microsoft).
- Profil multi-server di satu file konfigurasi, satu server aktif per proses.
- Handshake SVC, koneksi UDP terenkripsi, keep-alive, reconnect.
- **Pemutaran audio lokal berbasis proximity di sekitar bot:** satu antrean global dan satu stream Opus bersama yang dipancarkan dari posisi entitas bot (bukan stream pribadi per-player), sehingga seluruh pemain dalam radius dengar SVC di sekitar bot mendengar musik secara bersamaan dengan atenuasi jarak. Dilengkapi kontrol antrean dan volume.
- **Audio transmit-only (tanpa pemrosesan suara masuk):** bot hanya mengirim audio pemutaran; paket voice masuk dari pemain lain diabaikan/dibuang secara aman tanpa decoding, perekaman, maupun penerusan ke layanan lain.
- Join/leave grup voice SVC (termasuk berpassword) sebagai opsi distribusi bersama tambahan. Default saat di luar grup adalah mode proximity di sekitar posisi bot.
- **Perintah deterministik berbasis prefix dan kedekatan jarak (tidak global):** diterima dari whisper (atau chat publik jika diaktifkan), wajib lolos verifikasi UUID pemilik (`owners`), berada di dimensi yang sama dengan bot, dan berjarak ≤ `command_max_distance` dari posisi terbaru bot. Entitas pengirim yang tidak terlihat/di luar *tracking range* ditolak (*fail-closed*). Tersedia opsi eksplisit `owner_global_commands` (default kosong `[]`) dan `allow_nearby_music_commands` (default `false`).
- Jika server tanpa SVC: bot tetap berfungsi (gerak, chat, perintah non-voice), fitur voice/audio nonaktif dengan pesan jelas.

**v1.1 opsional (hanya setelah v1 lulus):** sumber audio URL (streaming non-AI, tanpa TTS/LLM).

**Di luar lingkup (Dinonaktifkan):**
- **Seluruh fitur AI voice chat:** integrasi LLM (termasuk API kompatibel OpenAI), perintah bahasa alami, TTS (text-to-speech), STT (speech-to-text), wake word, percakapan suara AI, serta perekaman atau transkripsi suara pemain lain.
- Pemutar musik pribadi / stream audio terpisah per-player (multi-queue/multi-stream dalam satu bot).
- Bedrock, bypass anti-bot/anti-cheat/captcha, spam, griefing, auto-farm yang melanggar aturan server.

## 3. Fakta Teknis (hasil riset 30 Des 2026 dari v1.0, verifikasi ulang di M0)

| Item | Temuan |
|---|---|
| Azalea | README menyebut mendukung Minecraft 26.4.1. Butuh Rust nightly |
| SVC 2.6.x | compatibility version 20, UDP AES-128-GCM |
| SVC 2.7.x | compatibility version 21, format berbeda |
| SVC 2.5.x | compatibility version 18, AES-CBC (tidak didukung v1) |
| Audio | Opus 48 kHz mono, frame 20 ms (960 sampel) |
| Datagram client | `0xFF`, UUID player, VarInt panjang, IV 12 byte + ciphertext GCM |
| Datagram server | `0xFF`, VarInt panjang, IV 12 byte + ciphertext GCM |
| Port default | 24454/UDP, bisa diubah server |
| Distribusi proximity sekitar bot | Verifikasi di source SVC pada M0: mekanisme broadcast paket mikrofon secara posisional dari lokasi entitas bot, pengaruh pengaturan jarak suara server, flag whisper/non-whisper (jika ada), serta interaksi dengan tipe grup SVC (normal/open/isolated) |
| Audio masuk (incoming voice) | Verifikasi ID/struktur paket di source SVC pada M0 agar paket audio pemain lain bisa dikenali dan langsung dibuang tanpa memutus keep-alive/ping |
| Deteksi posisi & dimensi pemain (Azalea) | Verifikasi di source Azalea yang di-pin pada M0: cara membaca dimensi dan posisi `(x, y, z)` bot serta entitas pemain berdasarkan UUID, perilaku saat pemain di luar *entity tracking range*/beda dimensi/vanish/spectator, dan batas range tracking server |

Referensi:
- Azalea: https://github.com/azalea-rs/azalea
- SVC resmi (sumber kebenaran protokol): https://github.com/henkelmax/simple-voice-chat
- Klien Rust MIT: https://github.com/JKearnsl/voice-chat
- Multi-versi: https://github.com/azalea-rs/azalea-viaversion

**Lisensi:** SVC berstatus All Rights Reserved. Pelajari protokolnya saja, jangan salin kode Java. Jika memakai kode proyek MIT, sertakan notice lisensinya.

**v1 menargetkan protokol 20.** Protokol 21 dibuat sebagai modul terpisah di balik trait yang sama, dan hanya diaktifkan jika sudah teruji pada server nyata. Pin versi Minecraft server uji agar cocok dengan commit Azalea.

## 4. Arsitektur

```
voicemate/
  Cargo.toml  rust-toolchain.toml  config.example.toml
  PROGRESS.md
  src/
    main.rs          # CLI, logging, shutdown
    config.rs        # load + validasi TOML
    bot/             # Azalea: connect, event, reconnect, posisi/gerak, lookup posisi & dimensi pemain
    voice/
      protocol.rs    # encode/decode paket (murni, tanpa I/O)
      crypto.rs      # AES-128-GCM
      session.rs     # state machine UDP; audio masuk dari player dibuang
    audio/
      decode.rs      # FFmpeg -> PCM 48k mono s16le
      player.rs      # satu antrean bersama, volume, Opus, pacing 20 ms
    assistant/
      commands.rs    # parser deterministik berbasis prefix (tanpa AI/LLM)
      permission.rs  # allowlist UUID, cek dimensi & radius proximity, rate limit
      actions.rs     # eksekusi aksi bot, musik, dan grup voice
  tests/
  docs/PROTOCOL.md  docs/AUDIT.md  README.md
```

**Catatan arsitektur eksplisit:**
- Tidak ada modul `ai/`, `llm/`, `tts/`, `stt/`, atau buffer/decoder untuk suara pemain lain.
- **Alur verifikasi perintah:** `Whisper/Chat -> Pastikan UUID pengirim -> Parse prefix & perintah -> Cek izin (owners / allow_nearby_music_commands) -> Cek dimensi & jarak <= command_max_distance (kecuali masuk owner_global_commands bagi owners) -> Cek mode offline -> Rate limit -> Eksekusi`.
- **Satu sumber suara (speaker dunia):** `audio/player.rs` menghasilkan satu stream Opus yang dikirim melalui `voice/session.rs` ke server SVC sebagai audio mikrofon/posisi entitas bot. Distribusi spasial ke semua pemain di sekitar bot ditangani server SVC berdasarkan posisi bot di dunia game.
- **State voice:** `Idle → SecretRequested → Authenticating → Checking → Connected → Backoff`.
- **State pemutaran audio:** `Stopped | Playing | Paused`.
- **Cakupan distribusi aktif:** `Proximity` (default, di sekitar posisi bot) atau `Group(<nama>)` saat bot bergabung ke grup voice lewat `!join`.
- Komunikasi bot, voice, dan audio lewat channel `tokio::mpsc` berkapasitas terbatas.

## 5. Fitur Perintah

Prefix default `!`, diterima dari whisper (atau chat publik jika `allow_public_chat_commands = true`). Secara default, semua perintah bersifat **deterministik**, **tidak global**, dan hanya diterima jika pengirim adalah UUID `owners` **dan** berada di dimensi yang sama dalam radius `command_max_distance` blok dari bot.

Jika `allow_nearby_music_commands = true`, pemain non-owner yang berada dalam radius `command_max_distance` dapat menjalankan perintah musik dasar saja (`!play`, `!queue`, `!skip`, `!pause`, `!resume`, `!stop`, `!vol`). Perintah grup, gerak, chat, dan sistem (`!join`, `!leave`, `!come`, `!follow`, `!goto`, `!halt`, `!say`, `!quit`) **selalu** mewajibkan UUID `owners`.

| Perintah | Fungsi | Terpengaruh `allow_nearby_music_commands` |
|---|---|---|
| `!help`, `!status`, `!ping` | info, status bot, status voice, mode distribusi (`proximity` / nama grup), lagu/antrean, volume, dan posisi bot | Tidak (khusus `owners`) |
| `!play <nama>`, `!queue`, `!skip`, `!pause`, `!resume`, `!stop` | kendali antrean musik bersama yang diputar di sekitar bot | Ya (jika diaktifkan) |
| `!vol <0-100>` | atur volume output bot (berlaku bagi semua pendengar di sekitar bot / grup) | Ya (jika diaktifkan) |
| `!join <grup> [password]`, `!leave` | masuk/keluar grup voice (default setelah `!leave`: kembali ke mode proximity di sekitar bot; perilaku grup mengikuti verifikasi M0) | Tidak (khusus `owners`) |
| `!come`, `!follow <player>`, `!goto x y z`, `!halt` | gerak (pathfinder); menggerakkan bot sekaligus memindahkan pusat suara proximity | Tidak (khusus `owners`) |
| `!say <teks>` | kirim chat teks (tolak teks berawalan `/`), bukan respons AI | Tidak (khusus `owners`) |
| `!quit` | keluar dengan rapi | Tidak (khusus `owners`) |

**Catatan operasional batas jarak:** dengan `owner_global_commands = []` (default), `!come`, `!stop`, maupun `!quit` tidak akan merespons bila pemilik berada di luar `command_max_distance` atau berbeda dimensi. Jika pemilik ingin bisa memanggil atau menghentikan bot dari jauh, tambahkan nama perintah secara eksplisit di konfigurasi (misalnya `owner_global_commands = ["come", "stop", "quit"]`). Pengecualian ini hanya berlaku untuk UUID `owners` dan tetap menolak pemain non-owner.

Tidak ada perintah AI, `!ask`, `!tts`, percakapan bahasa alami, atau perintah suara (voice command).

## 6. Keamanan, Privasi, dan Kebutuhan Non-Fungsional

- **Otorisasi berbasis UUID pengirim**, bukan teks chat. Jika UUID pengirim tidak bisa dipastikan (chat hasil format plugin), abaikan perintahnya. Di offline-mode UUID bisa dipalsukan, jadi dokumentasikan risikonya dan matikan perintah gerak/chat (`allow_unsafe_offline_commands = false`) secara default.
- **Pembatasan jarak perintah (proximity command gate) bersifat fail-closed:**
  - Wajib berada di dimensi yang sama dengan bot dan memenuhi jarak Euclidean 3D ≤ `command_max_distance` menggunakan koordinat terbaru saat pesan diterima.
  - Jika posisi atau dimensi bot/pengirim tidak tersedia (di luar *entity tracking range*, berbeda dimensi, *vanish*, atau koordinat non-finite `NaN`/`Inf`), perintah wajib ditolak.
  - **Jangan membocorkan lokasi bot:** respons penolakan tidak boleh mencantumkan angka jarak pasti maupun koordinat bot (mencegah triangulasi lokasi). Untuk pengirim yang bukan `owners` atau di luar radius, abaikan secara diam-diam (atau berikan pesan singkat tanpa detail koordinat hanya jika pengirim adalah `owners`, tetap terkena rate limit).
  - *Batas risiko di offline-mode:* gerbang jarak memblokir *spoofing* dari lokasi jauh, tetapi tidak menggantikan autentikasi server; penyerang yang mengetahui username pemilik masih dapat mendekati bot saat pemilik offline.
  - Jika `owner_global_commands` diaktifkan untuk `status`, pastikan balasan jarak jauh tetap tidak memaparkan koordinat sensitif jika tidak diinginkan (catat di README).
- **Privasi & AI voice chat nonaktif:** bot **tidak** merekam, menyimpan, me-decode, atau meneruskan audio masuk dari pemain lain. Tidak ada trafik jaringan ke API LLM, TTS, STT, atau layanan AI eksternal. Trafik keluar hanya menuju server Minecraft, port UDP SVC server, dan (bila `auth = "microsoft"`) endpoint autentikasi Microsoft.
- **Mitigasi gangguan audio area (proximity):** karena musik terdengar oleh semua pemain di sekitar posisi bot, `allow_nearby_music_commands` mati secara default, volume default disetel moderat (`default_volume = 50`), dan `!stop` selalu diprioritaskan untuk menghentikan audio seketika.
- `!play` hanya menerima nama file di dalam folder musik (cegah path traversal). FFmpeg dipanggil dengan argumen array, tanpa shell.
- Secret voice, token, dan password tidak boleh masuk log atau Git.
- Paket dari server dianggap tidak tepercaya: cek batas panjang, tidak boleh panic (termasuk paket suara masuk yang tidak diproses).
- Rate limit chat dan perintah (per UUID pengirim).
- Reconnect dengan exponential backoff (5 s sampai 5 menit). Berhenti jika di-ban atau tidak di-whitelist.
- Target (build release, 1 bot, sedang memutar audio): RAM di bawah 150 MB, CPU di bawah 10% satu core. Ukur dan laporkan angkanya.

Contoh `config.toml`:

```toml
active = "lokal"
music_dir = "./music"
command_prefix = "!"
owners = ["00000000-0000-0000-0000-000000000000"]

# Kontrol jalur dan jarak perintah (default: tidak global, fail-closed)
allow_public_chat_commands = false
allow_unsafe_offline_commands = false  # gerak & !say di offline-mode mati secara default
enforce_command_distance = true        # false hanya jika sengaja ingin perintah global
command_max_distance = 16.0            # blok (Euclidean 3D), validasi: finite dan (0.0, 256.0]
owner_global_commands = []             # kosong = semua perintah wajib dekat bot; contoh: ["come", "stop", "quit"]
allow_nearby_music_commands = false    # false = wajib UUID owners + dekat bot

default_volume = 50                    # 0-100, berlaku untuk output sekitar bot / grup

# Default audio: satu stream proximity bersama di sekitar posisi bot.
# Gunakan perintah !join / !leave jika perlu masuk ke grup voice SVC.
# Fitur AI voice chat (LLM, TTS, STT) dinonaktifkan dan tidak didukung di build ini.

[servers.lokal]
address = "127.0.0.1:25565"
auth = "offline"          # offline | microsoft
username = "VoiceMate"
voice = true
```

## 7. Kode Inti (acuan, belum dikompilasi)

Agent wajib mengompilasi, mengetes, dan menyesuaikan dengan API versi yang di-pin.

**Dependensi:** `azalea` (git, pin `rev`), `tokio`, `aes-gcm`, `rand`, `uuid`, `bytes`, `audiopus` atau `opus`, `serde`, `toml`, `tracing`, `anyhow`, `thiserror`.
**Tanpa dependensi AI:** dilarang menambahkan crate LLM, OpenAI SDK, TTS, STT, atau speech recognition.

**Validasi jarak perintah (murni, fail-closed)**

```rust
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldPos {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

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
        bot_pos.x, bot_pos.y, bot_pos.z,
        sender_pos.x, sender_pos.y, sender_pos.z,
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
```

Pembacaan `bot_dim`, `bot_pos`, `sender_dim`, dan `sender_pos` dari ECS Azalea wajib diverifikasi pada commit yang di-pin di M0. Jika entitas pengirim tidak ditemukan (`None`), gerbang izin langsung menolak perintah (kecuali nama perintah masuk `owner_global_commands` milik `owners`).

**VarInt, enkripsi, dan framing**

```rust
use aes_gcm::{aead::{Aead, KeyInit}, Aes128Gcm, Nonce};
use rand::RngCore;

pub fn write_varint(out: &mut Vec<u8>, mut v: u32) {
    loop {
        let b = (v & 0x7F) as u8;
        v >>= 7;
        if v == 0 { out.push(b); return; }
        out.push(b | 0x80);
    }
}

pub fn encrypt(key: &[u8; 16], plain: &[u8]) -> anyhow::Result<Vec<u8>> {
    let cipher = Aes128Gcm::new_from_slice(key)?;
    let mut iv = [0u8; 12];
    rand::thread_rng().fill_bytes(&mut iv);
    let ct = cipher
        .encrypt(Nonce::from_slice(&iv), plain)
        .map_err(|_| anyhow::anyhow!("enkripsi gagal"))?;
    Ok([iv.as_slice(), &ct].concat())
}

pub fn client_datagram(player: uuid::Uuid, key: &[u8; 16], plain: &[u8])
    -> anyhow::Result<Vec<u8>> {
    let enc = encrypt(key, plain)?;
    let mut out = vec![0xFF];
    out.extend_from_slice(player.as_bytes());
    write_varint(&mut out, u32::try_from(enc.len())?);
    out.extend(enc);
    Ok(out)
}
```

**Pengiriman audio proximity bersama dengan pacing 20 ms**

```rust
let mut tick = tokio::time::interval(std::time::Duration::from_millis(20));
tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
let mut seq: i64 = 0;

while let Some(mut frame) = frames.recv().await {   // frame: [i16; 960]
    tick.tick().await;
    // Di loop implementasi nyata, tangani sinyal pause/stop/skip lewat tokio::select!
    let gain = volume_percent
        .load(std::sync::atomic::Ordering::Relaxed)
        .min(100) as f32 / 100.0;
    for s in &mut frame {
        *s = ((*s as f32) * gain).clamp(i16::MIN as f32, i16::MAX as f32) as i16;
    }

    let mut buf = [0u8; 1275];
    let n = encoder.encode(&frame, &mut buf)?;
    // Satu stream mikrofon bersama; server SVC memancarkannya secara proximity
    // di sekitar posisi entitas bot (verifikasi layout & flag paket di source SVC).
    session.send_mic(&buf[..n], seq).await?;
    seq += 1;
}
session.send_end_of_stream(seq).await?;             // cek caranya di source SVC
```

**Decode audio**

```rust
tokio::process::Command::new("ffmpeg")
    .args(["-v", "error", "-nostdin", "-i"]).arg(&path)
    .args(["-f", "s16le", "-ar", "48000", "-ac", "1", "pipe:1"])
    .stdout(std::process::Stdio::piped())
    .kill_on_drop(true)
    .spawn()?;
```

Pastikan proses child FFmpeg dihentikan dan di-`wait()` secara eksplisit saat `!stop` atau `!skip` agar tidak meninggalkan proses yatim.

**Handshake & penanganan paket (pseudocode)**

```
setelah join:
  kirim custom payload "minecraft:register" -> daftar channel voicechat yang didengarkan
  kirim custom payload "voicechat:request_secret" -> compatibility version (20)
terima "voicechat:secret":
  parse secret, port, UUID, codec, MTU, voice_host, dst. (urutan field dari source)
  buka UDP (voice_host kosong = alamat server game)
  Authenticate -> AuthenticateAck -> ConnectionCheck -> ConnectionCheckAck
  Connected:
    - kirim satu stream audio mikrofon/proximity saat musik diputar
    - balas keep-alive dan ping; reconnect jika keep-alive hilang
    - paket suara masuk dari pemain lain: validasi panjang lalu langsung buang (tanpa decode/AI)
```

## 8. Milestone dan Gate

| M | Pekerjaan | Gate |
|---|---|---|
| 0 | Riset, pin versi, `docs/PROTOCOL.md` (termasuk mekanisme proximity bot, interaksi tipe grup SVC, identifikasi paket suara masuk, dan API Azalea untuk dimensi/posisi entitas pemain), server Paper + SVC lokal (skrip/Docker) | Semua paket, perilaku proximity/grup, dan cara lookup posisi pemain terdokumentasi dengan tautan sumber |
| 1 | Scaffold, config, CI, bot join + reconnect | Bot bertahan 10 menit, reconnect setelah server restart |
| 2 | Protocol + crypto + handshake + buang paket audio masuk | Unit test lulus, server mencatat bot tersambung voice |
| 3 | Audio pipeline (satu stream proximity bersama + volume + stop/skip bersih) | Terdengar serentak oleh minimal 2 client Java di sekitar bot dengan efek jarak (attenuation) tanpa putus-putus; pemain jauh di luar radius tidak mendengar (di luar grup); suara masuk dari pemain diabaikan |
| 4 | Perintah deterministik + permission UUID + gerbang jarak (`command_max_distance`) + gerak saat audio berjalan | Semua perintah, kasus penolakan jarak jauh/beda dimensi/entitas tak terlihat, opsi `owner_global_commands`, serta perpindahan pusat suara teruji; `!join`/`!leave` sesuai dokumentasi M0 |
| 5 | Hardening, Microsoft auth, Dockerfile, README | Bagian 9 lulus, tidak ada kode/config/dependensi AI voice chat |
| 6 | Audit (bagian 10) | Tidak ada temuan Critical/High/Medium terbuka |

## 9. Testing dan Definition of Done

Otomatis, semua harus lulus:

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all
cargo build --release
cargo audit
```

- **Unit test:** VarInt, roundtrip dan tamper test kripto, encode/decode paket (termasuk input rusak/terpotong), penanganan pembuangan paket audio masuk tanpa error/panic, scaling/clamping volume `0-100`, fungsi `is_within_range` (tepat di batas, di dalam, di luar, berbeda dimensi, koordinat `NaN`/`Inf`/ekstrem, `max_distance <= 0`), logika entitas hilang (*fail-closed*), pengecualian `owner_global_commands`, pembatasan perintah `allow_nearby_music_commands` (tetap memblokir perintah non-musik bagi non-owner), parser perintah (termasuk penolakan perintah AI/tidak dikenal), permission UUID, path traversal, config tidak valid.
- **Integration test:** mock UDP server untuk handshake, timeout, reconnect, verifikasi bahwa pemutaran mengirim **satu stream audio bersama** (tidak digandakan per-player), dan paket audio masuk dari pemain lain dibuang dengan aman.
- **E2E di server Paper + SVC nyata (minimal 2 client Java untuk uji proximity):**
  - Join dan voice connected.
  - **Proximity perintah:** perintah dari pemain `owners` di dalam `command_max_distance` berhasil; dari luar radius (masih ter-render maupun di luar *tracking range*/beda dimensi) ditolak tanpa membocorkan koordinat/jarak; setelah bot berpindah (`!come`/`!follow`/`!goto`), pusat validasi jarak ikut berpindah mengikuti bot.
  - **Proximity audio di sekitar bot:** 2 pemain di dekat bot mendengar musik yang sama secara serentak.
  - **Efek jarak (attenuation):** pemain yang menjauh ke luar radius dengar SVC tidak lagi mendengar musik.
  - **Speaker bergerak:** gunakan `!come` / `!follow` / `!goto` saat musik diputar dan pastikan pusat suara ikut berpindah mengikuti bot.
  - Kontrol musik (`!play`, `!skip`, `!pause`, `!resume`, `!stop`, `!vol`).
  - Grup voice (`!join` / `!leave`): verifikasi perilaku grup vs kembali ke proximity sesuai temuan M0.
  - AI voice chat nonaktif: berbicara lewat mikrofon di dekat bot tidak memicu perekaman, balasan suara, error, maupun panggilan jaringan keluar.
  - Restart server, port UDP diblokir, dan server tanpa SVC.
- **Soak test:** 2 jam memutar audio tanpa crash, memori stabil, tanpa proses FFmpeg yatim.
- **Uji dengar & jarak oleh pemilik** memakai minimal 2 client Java (agent menyiapkan checklist mencakup proximity audio, attenuation jarak, bot bergerak, batas jarak perintah, dan uji nonaktif AI voice chat; tandai "menunggu verifikasi manusia" sampai dikonfirmasi).
- **README:** instalasi, konfigurasi, penjelasan perilaku proximity audio vs grup, perilaku batas jarak perintah & opsi pengecualian `owner_global_commands`, pernyataan AI voice chat nonaktif, deploy (systemd/Docker), troubleshooting.

## 10. Audit Wajib

Lakukan setelah M5, sebaiknya oleh sub-agent atau sesi baru yang tidak menulis kodenya. Periksa:

1. Kesesuaian tiap requirement PRD (tabel requirement → kode → test), termasuk kepastian bahwa audio bersifat **proximity bersama di sekitar bot** (bukan per-player stream), **perintah dibatasi jarak secara fail-closed** (bukan global secara default), dan **tidak ada fitur/stub AI voice chat**.
2. Kesesuaian protokol dengan source SVC (termasuk perilaku broadcast paket mikrofon dan tipe grup) serta kesesuaian lookup posisi/dimensi dengan source Azalea yang di-pin.
3. Keamanan & privasi: otorisasi UUID, bypass jarak saat posisi entitas hilang/basi/beda dimensi, kebocoran koordinat di pesan penolakan, `owner_global_commands` & `allow_nearby_music_commands` (default aman dan tidak bisa membuka perintah sensitif ke non-owner), traversal, injeksi proses, kebocoran secret, input server berbahaya, mitigasi spam audio proximity, serta **audit koneksi keluar** (tidak ada trafik ke API LLM/TTS/STT dan audio masuk tidak disimpan/di-decode).
4. Konkurensi: deadlock, task bocor, antrean penuh, proses FFmpeg yatim saat stop/skip.
5. Dependensi: `cargo audit`, lisensi, dan tidak ada crate AI/LLM/TTS/STT.

Tulis hasil di `docs/AUDIT.md` (severity, lokasi, perbaikan, status). Perbaiki, tambah regression test, lalu ulangi audit sampai bersih.

Laporan akhir harus memuat: yang sudah diverifikasi (dengan bukti), yang belum bisa diverifikasi, dan keterbatasan yang diketahui.
