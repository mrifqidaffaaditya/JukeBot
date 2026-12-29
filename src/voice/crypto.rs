use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use rand::RngCore;
use thiserror::Error;

pub const SECRET_LEN: usize = 16;
pub const IV_LEN: usize = 12;
pub const TAG_LEN: usize = 16;
pub const MIN_ENCRYPTED_LEN: usize = IV_LEN + TAG_LEN;

#[derive(Debug, Error)]
pub enum CryptoError {
    #[error("ciphertext terlalu pendek ({0} byte)")]
    TooShort(usize),
    #[error("enkripsi AES-128-GCM gagal")]
    EncryptFailed,
    #[error("dekripsi/verifikasi tag AES-128-GCM gagal")]
    DecryptFailed,
    #[error("panjang kunci tidak valid")]
    InvalidKey,
}

/// Encrypts `plain` using AES-128-GCM with a fresh random 12-byte IV.
/// Output layout: `IV (12 bytes) || ciphertext || tag (16 bytes)`.
pub fn encrypt(key: &[u8; SECRET_LEN], plain: &[u8]) -> Result<Vec<u8>, CryptoError> {
    let cipher = Aes128Gcm::new_from_slice(key).map_err(|_| CryptoError::InvalidKey)?;
    let mut iv = [0u8; IV_LEN];
    rand::thread_rng().fill_bytes(&mut iv);
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&iv), plain)
        .map_err(|_| CryptoError::EncryptFailed)?;
    let mut out = Vec::with_capacity(IV_LEN + ciphertext.len());
    out.extend_from_slice(&iv);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

/// Decrypts an AES-128-GCM payload formatted as `IV (12 bytes) || ciphertext || tag (16 bytes)`.
pub fn decrypt(key: &[u8; SECRET_LEN], payload: &[u8]) -> Result<Vec<u8>, CryptoError> {
    if payload.len() < MIN_ENCRYPTED_LEN {
        return Err(CryptoError::TooShort(payload.len()));
    }
    let (iv, ciphertext) = payload.split_at(IV_LEN);
    let cipher = Aes128Gcm::new_from_slice(key).map_err(|_| CryptoError::InvalidKey)?;
    cipher
        .decrypt(Nonce::from_slice(iv), ciphertext)
        .map_err(|_| CryptoError::DecryptFailed)
}
