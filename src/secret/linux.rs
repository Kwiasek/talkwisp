//! Passwords are encrypted with a random key kept in the desktop's keyring (Secret Service).
//! Without a keyring passwords are not saved at all.

use std::sync::OnceLock;

use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};

const NONCE: usize = 12;

#[cfg(not(test))]
fn load(create: bool) -> Option<Key> {
    let read = move || -> keyring::Result<Vec<u8>> {
        let entry = keyring::Entry::new("talkwisp", "password-key")?;
        match entry.get_secret() {
            Err(keyring::Error::NoEntry) if create => {
                let key = ChaCha20Poly1305::generate_key(&mut OsRng);
                entry.set_secret(&key)?;
                Ok(key.to_vec())
            }
            r => r,
        }
    };
    // The keyring library blocks on its own runtime, which must not happen inside ours.
    match std::thread::spawn(read).join().ok()? {
        Ok(key) if key.len() == 32 => Some(*Key::from_slice(&key)),
        Ok(_) => None,
        Err(error) => {
            tracing::warn!(%error, "The keyring is not available");
            None
        }
    }
}

#[cfg(test)]
fn load(_: bool) -> Option<Key> {
    Some(*Key::from_slice(&[7; 32]))
}

fn cipher(create: bool) -> Option<ChaCha20Poly1305> {
    static KEY: OnceLock<Key> = OnceLock::new();
    if KEY.get().is_none() {
        let _ = KEY.set(load(create)?);
    }
    KEY.get().map(ChaCha20Poly1305::new)
}

pub fn seal(text: &str) -> Option<String> {
    let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
    let data = cipher(true)?.encrypt(&nonce, text.as_bytes()).ok()?;
    Some(nonce.iter().chain(&data).map(|b| format!("{b:02x}")).collect())
}

pub fn open(sealed: &str) -> Option<String> {
    let data: Vec<u8> = sealed
        .as_bytes()
        .chunks(2)
        .map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
        .collect::<Option<_>>()?;
    let (nonce, data) = data.split_at_checked(NONCE)?;
    String::from_utf8(cipher(false)?.decrypt(Nonce::from_slice(nonce), data).ok()?).ok()
}
