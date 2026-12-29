# Progress — JukeBot

Proyek dibangun mengikuti `PRD.md` v1.2 (30 Desember 2026).

| Milestone | Status | Catatan |
|---|---|---|
| M0: Riset & pin versi | Selesai | `docs/PROTOCOL.md` ditulis dari source Azalea (`6b579420f5e1c49ba507365bc11d8985aef2e0a6`) dan SVC `2.6.x/26.4` (`e764d240d23680247b50ae8797f45ede1ccc737d`). |
| M1: Scaffold, config, bot + reconnect | Kode selesai (belum dikompilasi) | Rust belum terpasang di mesin (user akan install sendiri). |
| M2: Protocol, crypto, UDP session, drop incoming audio | Kode selesai (belum dikompilasi) | Unit & mock integration test sudah ditulis. |
| M3: Audio pipeline (proximity bersama, pacing 20 ms, FFmpeg) | Kode selesai (belum dikompilasi) | Satu stream bersama; FFmpeg di-kill & di-wait saat stop/skip. |
| M4: Commands, permission UUID, proximity command gate | Kode selesai (belum dikompilasi) | Fail-closed, tanpa bocor koordinat, tanpa fitur AI. |
| M5: Hardening, Dockerfile, README | Selesai (menunggu verifikasi build) | `Dockerfile`, `config.example.toml`, `README.md`, `scripts/setup-paper-svc.sh`. |
| M6: Audit | Draft awal selesai | `docs/AUDIT.md` dibuat; perlu dijalankan ulang setelah `cargo test`/`clippy`/`audit` dan E2E. |
