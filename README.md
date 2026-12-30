# JukeBot

Bot musik & perintah deterministik berbasis Rust untuk server Minecraft Java dengan **Simple Voice Chat (SVC)** protokol v20 (`2.6.x/26.4`).

> **Pernyataan Privasi & Non-AI:** Seluruh fitur **AI voice chat** (LLM, perintah bahasa alami, TTS, STT, wake word, perekaman atau transkripsi suara pemain lain) **dinonaktifkan dan tidak didukung** di JukeBot. Bot bersifat **transmit-only**: paket audio masuk dari pemain lain (`0x02`/`0x03`/`0x04`) langsung dibuang tanpa decoding, buffering, perekaman, maupun penerusan ke layanan eksternal.

## Fitur Utama

- **Audio proximity bersama di sekitar bot:** satu antrean global dan satu stream Opus 48 kHz mono (frame 20 ms) yang dipancarkan dari posisi entitas bot (`MicPacket`, `whispering = false`). Semua pemain di radius dengar SVC sekitar bot mendengar musik secara serentak dengan atenuasi jarak.
- **Dukungan grup voice SVC (`!join` / `!leave`):**
  - Default (di luar grup): mode `proximity`.
  - Grup tipe `OPEN`: terdengar oleh anggota grup **dan** pemain di sekitar bot.
  - Grup tipe `NORMAL` / `ISOLATED`: hanya terdengar oleh anggota grup.
  - Setelah `!leave`, bot kembali ke mode `proximity`.
- **Gerbang perintah berbasis jarak (fail-closed):**
  - Secara default (`enforce_command_distance = true`), perintah hanya dijalankan jika pengirim adalah UUID `owners`, berada di dimensi yang sama, dan berjarak Euclidean 3D `<= command_max_distance` blok dari bot.
  - Jika posisi/dimensi bot atau pengirim tidak tersedia (di luar *entity tracking range*, *vanish*, beda dimensi, atau koordinat non-finite `NaN`/`Inf`), perintah ditolak.
  - Pesan penolakan tidak pernah mencantumkan jarak pasti maupun koordinat bot.
  - **Pengecualian jarak jauh (`owner_global_commands`):** default kosong `[]`. Jika pemilik ingin menjalankan perintah tertentu dari jauh (misalnya `["come", "stop", "quit"]`), tambahkan secara eksplisit di `config.toml`. Pengecualian ini hanya berlaku untuk `owners`.
  - Jika `status` dimasukkan ke `owner_global_commands`, balasan `!status` tetap tidak membocorkan koordinat bot.
- **Kontrol musik pemain sekitar (`allow_nearby_music_commands`):** default `false`. Jika diaktifkan, pemain non-owner di dalam radius `command_max_distance` hanya dapat memakai perintah musik dasar (`!play`, `!queue`, `!skip`, `!pause`, `!resume`, `!stop`, `!vol`). Perintah grup, gerak, chat, dan sistem selalu wajib UUID `owners`.
- **Mode offline aman:** perintah gerak dan `!say` dinonaktifkan secara default di offline-mode (`allow_unsafe_offline_commands = false`).
- **Auto login/register plugin auth server (`[servers.<nama>.auth_plugin]`):** mendukung server dengan plugin auth (AuthMe, nLogin, LibreLogin, LoginSecurity, dll.) lewat `/login` dan `/register`. Password disarankan lewat `password_env` dan selalu disamarkan dari log (`<redacted>`). Bot hanya merespons pesan sistem server (bukan chat/whisper pemain) agar tidak bisa di-spoof.

## Prasyarat

- Rust `nightly` (di-pin lewat `rust-toolchain.toml`, Edition 2024).
- Dependensi sistem (Ubuntu/Debian):
  ```bash
  sudo apt update && sudo apt install -y ffmpeg libopus-dev pkg-config cmake build-essential libssl-dev
  ```
- Akses git ke repository Azalea yang di-pin pada commit `6b579420f5e1c49ba507365bc11d8985aef2e0a6`.

## Instalasi & Build

```bash
cp config.example.toml config.toml
# Edit config.toml: isi UUID owners, alamat server, mode auth, dan letakkan file audio di ./music
# (config.toml sudah masuk .gitignore agar secret/password tidak ikut ter-push)

# Check & test inti (protokol, kripto, audio scaling, parser, permission gate, auth plugin, mock UDP):
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all

# Build penuh dengan integrasi Minecraft (Azalea) & encoder Opus:
cargo build --release --features "minecraft,opus"
```

## Menjalankan Bot

- **Tanpa plugin auth (`/login`/`/register`):**
  ```bash
  ./target/release/jukebot --config config.toml
  ```
- **Dengan plugin auth aktif (`auth_plugin.enabled = true`, disarankan pakai `password_env`):**
  ```bash
  JUKEBOT_AUTH_PASSWORD="password_bot_kamu" ./target/release/jukebot --config config.toml
  ```
- **Menjalankan di background dengan PM2 ([ecosystem.config.cjs](file:///home/aditya/project/JukeBot/ecosystem.config.cjs)):**
  ```bash
  pm2 start ecosystem.config.cjs
  pm2 logs jukebot
  ```

## Konfigurasi Profil Server & Auth Plugin

Nama bagian `[servers.<nama>]` (default `"lokal"`) hanyalah **label profil server** dan bebas diganti selama nilainya sama dengan `active`:

```toml
active = "myserver"

[servers.myserver]
address = "play.example.com:25565"
auth = "offline"          # offline | microsoft
username = "JukeBot"
voice = true

[servers.myserver.auth_plugin]
enabled = true
password_env = "JUKEBOT_AUTH_PASSWORD"
# password = ""           # fallback opsional (config.toml sudah di-.gitignore)
login_command = "/login {password}"
register_command = "/register {password} {password}"
auto_respond = true       # hanya merespons pesan sistem server (anti-spoof)
send_on_spawn = false     # true = kirim login_command otomatis setelah spawn
delay_ms = 1500
max_attempts = 3
cooldown_ms = 5000
```

> Password tidak pernah dicetak di log maupun output `Debug` (`<redacted>`).

## Deploy dengan Docker

```bash
docker build -t jukebot .
docker run --rm -it \
  -v "$(pwd)/config.toml:/app/config.toml:ro" \
  -v "$(pwd)/music:/app/music:ro" \
  jukebot
```

## Daftar Perintah

Prefix default `!`, diterima dari whisper (atau chat publik jika `allow_public_chat_commands = true`).

| Perintah | Fungsi | Terpengaruh `allow_nearby_music_commands` |
|---|---|---|
| `!help`, `!status`, `!ping` | Info, status bot/voice, mode distribusi (`proximity` / grup), volume & antrean | Tidak (khusus `owners`) |
| `!play <nama>`, `!queue`, `!skip`, `!pause`, `!resume`, `!stop` | Kendali antrean musik bersama | Ya (jika diaktifkan; **terkunci saat mode `!loop` aktif**) |
| `!vol <0-100>` | Atur volume output (berlaku untuk semua pendengar) | Ya (jika diaktifkan; **terkunci saat mode `!loop` aktif**) |
| `!loop [track\|queue\|off]` | Ulang lagu/antrean terus-menerus & kunci kontrol dari non-owner | Tidak (khusus `owners`) |
| `!join <grup> [password]`, `!leave` | Masuk/keluar grup voice SVC | Tidak (khusus `owners`) |
| `!come`, `!follow <player>`, `!goto x y z`, `!halt` | Gerak pathfinder (ikut memindahkan pusat suara proximity) | Tidak (khusus `owners`) |
| `!say <teks>` | Kirim chat teks (menolak teks berawalan `/`) | Tidak (khusus `owners`) |
| `!quit` | Keluar dengan rapi | Tidak (khusus `owners`) |

## Troubleshooting

- **Server tanpa Simple Voice Chat:** bot tetap berfungsi untuk chat/gerak/perintah non-voice; status menampilkan `svc=false` dan fitur audio nonaktif.
- **Perintah dari pemilik diabaikan:** pastikan pengirim berada di dalam `command_max_distance` blok dan dimensi yang sama, atau tambahkan perintah ke `owner_global_commands`.
- **Mode offline diabaikan untuk `!come`/`!say`:** memang dimatikan secara default demi keamanan; aktifkan `allow_unsafe_offline_commands = true` hanya di server lokal tepercaya.
- **Audio tidak terdengar:** pastikan `ffmpeg` terpasang, build menggunakan feature `opus`, port UDP SVC (default `24454`) terbuka, dan state voice `Connected`.
- **Pemain berbicara tidak ditanggapi:** ini disengaja; JukeBot bersifat transmit-only tanpa fitur AI voice chat.

## Checklist Verifikasi Manual (Menunggu Verifikasi Manusia)

- [ ] 2 client Java di dekat bot mendengar musik yang sama secara serentak.
- [ ] Pemain yang menjauh ke luar radius dengar SVC tidak lagi mendengar musik (attenuation).
- [ ] `!come` / `!follow` / `!goto` saat musik diputar memindahkan pusat suara mengikuti bot.
- [ ] Perintah dari dalam `command_max_distance` berhasil; dari luar radius / beda dimensi ditolak tanpa membocorkan koordinat.
- [ ] `!join` / `!leave` sesuai perilaku tipe grup (`OPEN` vs `NORMAL`/`ISOLATED`) dan kembali ke `proximity`.
- [ ] Berbicara lewat mikrofon di dekat bot tidak memicu perekaman, balasan suara, error, maupun trafik jaringan eksternal.
