//! Encryption key management in the macOS login Keychain, with clean fallback
//! to ephemeral in-memory storage when the Keychain is refused or unavailable.

use crate::clipboard::crypto::ClipCipher;

/// How the encryption key was obtained.
#[derive(Clone)]
pub enum KeyResolution {
    /// Loaded from or stored in the macOS Keychain; persistent storage may be used.
    Persistent([u8; 32]),
    /// Keychain refused or was unavailable; history must stay in memory only.
    InMemoryOnly {
        /// Ephemeral random key used in RAM.
        ephemeral_key: [u8; 32],
        /// Human-readable reason surfaced in Settings.
        reason: String,
    },
}

/// Strategy used by `ClipboardManager` to obtain its encryption key.
#[derive(Clone)]
pub enum KeySource {
    /// Production/dev macOS Keychain lookup.
    SystemKeychain,
    /// Explicit key supplied by deterministic tests.
    Provided([u8; 32]),
    /// Simulated Keychain refusal for deterministic tests.
    Refused(String),
}

impl KeySource {
    /// Resolve the key according to this source.
    #[must_use]
    pub fn resolve(&self) -> KeyResolution {
        match self {
            Self::Provided(key) => KeyResolution::Persistent(*key),
            Self::Refused(reason) => KeyResolution::InMemoryOnly {
                ephemeral_key: ClipCipher::generate_key().unwrap_or([0x5Au8; 32]),
                reason: reason.clone(),
            },
            Self::SystemKeychain => resolve_system_keychain(),
        }
    }
}

#[cfg(target_os = "macos")]
fn resolve_system_keychain() -> KeyResolution {
    use security_framework::passwords::{get_generic_password, set_generic_password};

    const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;
    let service = if openlogi_core::paths::is_dev_profile() {
        "org.openlogi.dev.clipboard"
    } else {
        "org.openlogi.clipboard"
    };
    let account = "aes256gcm-key-v1";

    match get_generic_password(service, account) {
        Ok(bytes) => {
            if let Ok(key) = <[u8; 32]>::try_from(bytes.as_slice()) {
                return KeyResolution::Persistent(key);
            }
            // Stored item had unexpected length; rotate it.
            let Ok(fresh) = ClipCipher::generate_key() else {
                return KeyResolution::InMemoryOnly {
                    ephemeral_key: [0xA5u8; 32],
                    reason: "system CSPRNG unavailable".to_owned(),
                };
            };
            match set_generic_password(service, account, &fresh) {
                Ok(()) => KeyResolution::Persistent(fresh),
                Err(err) => KeyResolution::InMemoryOnly {
                    ephemeral_key: fresh,
                    reason: format!("Keychain update refused (OSStatus {})", err.code()),
                },
            }
        }
        Err(err) if err.code() == ERR_SEC_ITEM_NOT_FOUND => {
            let Ok(fresh) = ClipCipher::generate_key() else {
                return KeyResolution::InMemoryOnly {
                    ephemeral_key: [0xA5u8; 32],
                    reason: "system CSPRNG unavailable".to_owned(),
                };
            };
            match set_generic_password(service, account, &fresh) {
                Ok(()) => KeyResolution::Persistent(fresh),
                Err(set_err) => KeyResolution::InMemoryOnly {
                    ephemeral_key: fresh,
                    reason: format!("Keychain write refused (OSStatus {})", set_err.code()),
                },
            }
        }
        Err(err) => KeyResolution::InMemoryOnly {
            ephemeral_key: ClipCipher::generate_key().unwrap_or([0xA5u8; 32]),
            reason: format!("Keychain access refused (OSStatus {})", err.code()),
        },
    }
}

#[cfg(not(target_os = "macos"))]
fn resolve_system_keychain() -> KeyResolution {
    KeyResolution::InMemoryOnly {
        ephemeral_key: ClipCipher::generate_key().unwrap_or([0xA5u8; 32]),
        reason: "clipboard history is currently supported on macOS only".to_owned(),
    }
}
