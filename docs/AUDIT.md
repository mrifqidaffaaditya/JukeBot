# Audit Report — JukeBot (Initial Pre-Compile Pass)

Tanggal: 30 Desember 2026  
Status verifikasi mesin: **Rust toolchain (`rustc`/`cargo`) belum terpasang** (user akan memasang sendiri), sehingga `cargo fmt --check`, `cargo clippy`, `cargo test`, `cargo build --release`, dan `cargo audit` belum dijalankan di mesin ini.

## 1. Kesesuaian Requirement PRD → Kode → Test

| Requirement PRD | Lokasi Kode | Test | Status |
|---|---|---|---|
| Protokol SVC v20 (2.6.x/26.4), AES-128-GCM, VarInt | `src/voice/protocol.rs`, `src/voice/crypto.rs` | `tests/unit_tests.rs`, `tests/mock_udp_session.rs` | Kode sesuai source SVC `e764d240d23680247b50ae8797f45ede1ccc737d`; **belum dikompilasi/dijalankan** |
| Audio proximity bersama (1 antrean, 1 stream Opus, `whispering = false`) | `src/audio/player.rs`, `src/voice/session.rs` | `tests/mock_udp_session.rs` | Terverifikasi secara desain; **menunggu uji dengar 2 client Java** |
| Transmit-only (buang paket suara masuk `0x02`/`0x03`/`0x04`) | `src/voice/protocol.rs`, `src/voice/session.rs` | `unit_tests::incoming_audio_packets_are_discarded_safely`, `mock_udp_session` | Terverifikasi secara kode |
| Tanpa fitur AI voice chat (LLM/TTS/STT) | Seluruh `Cargo.toml` & `src/` | `unit_tests::command_parser_rejects_ai_and_slash_say`, `config_validation_rejects_invalid_values` | Bersih — tidak ada crate, modul, stub, atau config AI |
| Otorisasi UUID & proximity command gate fail-closed | `src/assistant/permission.rs`, `src/bot/mod.rs` | `unit_tests::is_within_range_edge_cases`, `permission_gate_enforces_uuid_distance_global_and_nearby_music` | Terverifikasi secara kode |
| Pencegahan kebocoran koordinat di penolakan & status | `src/bot/mod.rs`, `src/assistant/actions.rs` | Code review | Penolakan diabaikan diam-diam; `!status` tidak memaparkan koordinat |
| Path traversal & tanpa shell untuk FFmpeg | `src/audio/decode.rs` | `unit_tests::path_traversal_is_blocked` | `Command::new("ffmpeg")` dengan argumen array, `kill_on_drop(true)`, explicit `kill()` + `wait()` |
| Rate limit per UUID & offline safety default | `src/assistant/permission.rs`, `src/config.rs` | `unit_tests::permission_gate_enforces_uuid_distance_global_and_nearby_music` | Default `allow_unsafe_offline_commands = false`, `allow_nearby_music_commands = false`, `owner_global_commands = []` |

## 2. Catatan / Temuan Terbuka

| Severity | Lokasi | Deskripsi | Rencana Perbaikan |
|---|---|---|---|
| Info | Lingkungan build | Rust belum terpasang; `ffmpeg` dan `libopus-dev` belum terpasang; `sudo` butuh password. | User memasang Rust (`nightly`), `ffmpeg`, dan `libopus-dev`, lalu jalankan perintah verifikasi di `README.md`. |
| Low | `src/bot/mod.rs` (feature `minecraft`) | Wiring `bot_cmd_rx` (`Come`, `Follow`, `Goto`, `Halt`, `Say`, `SendCustomPayload`, `Quit`) dan `voice_rx` task di dalam `start_azalea_bot` perlu diuji kompilasi & runtime bersama commit Azalea `6b579420f5e1c49ba507365bc11d8985aef2e0a6`. | Selesaikan saat kompilasi `--features "minecraft,opus"` dan uji E2E di server Paper + SVC nyata. |
| Info | E2E & Soak Test | Belum ada server Paper + SVC 26.4.1 & 2 client Java untuk uji E2E proximity/attenuation/soak 2 jam. | Gunakan `scripts/setup-paper-svc.sh` dan checklist di `README.md`. |

## 3. Audit Koneksi Keluar & Privasi

- Tidak ada crate atau panggilan HTTP/WebSocket ke API LLM, OpenAI, TTS, STT, atau layanan AI eksternal.
- Koneksi keluar hanya ke: server Minecraft (TCP), port UDP SVC server, dan (bila `auth = "microsoft"`) autentikasi Microsoft lewat Azalea.
- Secret SVC disamarkan pada `Debug` impl (`"<redacted>"`) dan tidak dicetak ke log.
