use std::path::{Component, Path, PathBuf};
use std::process::Stdio;

use thiserror::Error;
use tokio::process::{Child, Command};

#[derive(Debug, Error)]
pub enum DecodeError {
    #[error("nama file tidak valid atau upaya path traversal ditolak")]
    InvalidPath,
    #[error("file musik tidak ditemukan")]
    NotFound,
    #[error("gagal menjalankan FFmpeg: {0}")]
    Spawn(std::io::Error),
}

/// Resolves a user-supplied track name strictly inside `music_dir`.
///
/// Rejects:
/// - empty names
/// - absolute paths
/// - parent directory traversal (`..`)
/// - symlinks or resolved paths escaping `music_dir`
/// - null bytes
pub fn resolve_track_path(music_dir: &Path, requested_name: &str) -> Result<PathBuf, DecodeError> {
    let trimmed = requested_name.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return Err(DecodeError::InvalidPath);
    }

    let rel = Path::new(trimmed);
    if rel.is_absolute() {
        return Err(DecodeError::InvalidPath);
    }

    for component in rel.components() {
        match component {
            Component::Normal(_) => {}
            Component::CurDir
            | Component::ParentDir
            | Component::RootDir
            | Component::Prefix(_) => {
                return Err(DecodeError::InvalidPath);
            }
        }
    }

    let canonical_base = std::fs::canonicalize(music_dir).map_err(|_| DecodeError::NotFound)?;
    let candidate = canonical_base.join(rel);
    let canonical_target = std::fs::canonicalize(&candidate).map_err(|_| DecodeError::NotFound)?;

    if !canonical_target.starts_with(&canonical_base) || !canonical_target.is_file() {
        return Err(DecodeError::InvalidPath);
    }

    Ok(canonical_target)
}

/// Spawns FFmpeg with array arguments (never through a shell) producing
/// 48 kHz mono signed 16-bit little-endian PCM on stdout.
pub fn spawn_ffmpeg_decoder(path: &Path) -> Result<Child, DecodeError> {
    Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args(["-f", "s16le", "-ar", "48000", "-ac", "1", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(DecodeError::Spawn)
}

/// Explicitly kills and reaps an FFmpeg child process to prevent orphan processes.
pub async fn stop_ffmpeg_decoder(mut child: Child) {
    let _ = child.kill().await;
    let _ = child.wait().await;
}
