//! AES-256-GCM authenticated encryption at rest for clipboard metadata and
//! payloads, backed by `ring`.

use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use thiserror::Error;

const CIPHER_VERSION: u8 = 1;

/// Failure encrypting or decrypting a clipboard record.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CryptoError {
    /// OS CSPRNG failed to produce random bytes.
    #[error("system CSPRNG unavailable")]
    RngUnavailable,
    /// Ciphertext was truncated, carried an unknown version, or failed GCM tag
    /// authentication (corrupt record or wrong key).
    #[error("authenticated decryption failed")]
    AuthenticationFailed,
}

/// Authenticated symmetric cipher wrapping a 256-bit key.
#[derive(Clone)]
pub struct ClipCipher {
    key: LessSafeKey,
    rng: SystemRandom,
}

impl std::fmt::Debug for ClipCipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClipCipher").finish_non_exhaustive()
    }
}

impl ClipCipher {
    /// Construct from an explicit 32-byte key.
    pub fn from_key(raw_key: [u8; 32]) -> Result<Self, CryptoError> {
        let unbound = UnboundKey::new(&AES_256_GCM, &raw_key)
            .map_err(|_| CryptoError::AuthenticationFailed)?;
        Ok(Self {
            key: LessSafeKey::new(unbound),
            rng: SystemRandom::new(),
        })
    }

    /// Generate a fresh 32-byte key from the OS CSPRNG.
    pub fn generate_key() -> Result<[u8; 32], CryptoError> {
        let rng = SystemRandom::new();
        let mut raw = [0u8; 32];
        rng.fill(&mut raw)
            .map_err(|_| CryptoError::RngUnavailable)?;
        Ok(raw)
    }

    /// Construct a cipher with an ephemeral random key (used for tests and
    /// Keychain-refused in-memory fallback).
    pub fn random() -> Result<Self, CryptoError> {
        Self::from_key(Self::generate_key()?)
    }

    /// Encrypt `plaintext` under `aad`, returning `[v1 || 12-byte nonce || ciphertext || 16-byte tag]`.
    pub fn encrypt(&self, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let mut nonce_bytes = [0u8; NONCE_LEN];
        self.rng
            .fill(&mut nonce_bytes)
            .map_err(|_| CryptoError::RngUnavailable)?;
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);

        let mut out = Vec::with_capacity(1 + NONCE_LEN + plaintext.len() + AES_256_GCM.tag_len());
        out.push(CIPHER_VERSION);
        out.extend_from_slice(&nonce_bytes);
        out.extend_from_slice(plaintext);

        let tag = self
            .key
            .seal_in_place_separate_tag(nonce, Aad::from(aad), &mut out[1 + NONCE_LEN..])
            .map_err(|_| CryptoError::AuthenticationFailed)?;
        out.extend_from_slice(tag.as_ref());
        Ok(out)
    }

    /// Decrypt and authenticate `ciphertext` under `aad`.
    pub fn decrypt(&self, aad: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, CryptoError> {
        let header_len = 1 + NONCE_LEN;
        if ciphertext.len() < header_len + AES_256_GCM.tag_len() {
            return Err(CryptoError::AuthenticationFailed);
        }
        if ciphertext[0] != CIPHER_VERSION {
            return Err(CryptoError::AuthenticationFailed);
        }
        let mut nonce_bytes = [0u8; NONCE_LEN];
        nonce_bytes.copy_from_slice(&ciphertext[1..header_len]);
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);

        let mut in_out = ciphertext[header_len..].to_vec();
        let plain = self
            .key
            .open_in_place(nonce, Aad::from(aad), &mut in_out)
            .map_err(|_| CryptoError::AuthenticationFailed)?;
        let plain_len = plain.len();
        in_out.truncate(plain_len);
        Ok(in_out)
    }
}
