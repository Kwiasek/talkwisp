//! Taking over an identity from the TeamSpeak client. Servers tie groups and permissions to it.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use tsclientlib::Identity;

use crate::settings::Store;

/// Exported files have a few hundred bytes.
const MAX_FILE: u64 = 64 * 1024;

pub fn uid(id: &Identity) -> String {
    id.key().to_pub().get_uid()
}

/// Reads a file made with "Export" in the TeamSpeak client.
pub fn read(path: &Path) -> Result<Identity> {
    let size = std::fs::metadata(path)?.len();
    if size > MAX_FILE {
        bail!(tr!("This file has no TeamSpeak identity"));
    }
    parse(&String::from_utf8_lossy(&std::fs::read(path)?))
}

fn parse(text: &str) -> Result<Identity> {
    let none = || anyhow!(tr!("This file has no TeamSpeak identity"));
    let key = text.lines().find_map(|l| l.trim().strip_prefix("identity=")).ok_or_else(none)?.trim().trim_matches('"').to_string();
    // The library was not made for damaged keys.
    let mut id = std::panic::catch_unwind(|| Identity::new_from_ts_str(&key)).map_err(|_| none())?.map_err(|_| none())?;
    if id.level() < 8 {
        id.upgrade_level(8);
    }
    Ok(id)
}

impl Store {
    fn previous(&self) -> PathBuf {
        self.dir().join("identity.previous.json")
    }

    /// Unique ID of the identity in use and whether there is an earlier one to go back to.
    pub fn identity_state(&self) -> Result<(String, bool)> {
        Ok((uid(&self.identity()?), self.previous().exists()))
    }

    /// Starts using another identity. The current one is kept, because it cannot be made again.
    pub fn replace_identity(&self, new: &Identity) -> Result<()> {
        let current = self.identity().context(tr!("The current identity could not be kept"))?;
        if uid(&current) == uid(new) {
            // The same one, maybe with a higher level.
            return if new.level() > current.level() { self.save_identity(new) } else { Ok(()) };
        }
        let previous = self.previous();
        if let Ok(text) = std::fs::read_to_string(&previous) {
            let old = serde_json::from_str::<Identity>(&text).map(|i| uid(&i)).unwrap_or_default();
            // Only one can be restored with a button; the others stay as files.
            if old != uid(new) && old != uid(&current) {
                let name: String = old.chars().filter(char::is_ascii_alphanumeric).take(12).collect();
                let mut n = 0;
                let free = loop {
                    let p = self.dir().join(format!("identity.{name}-{n}.json"));
                    if !p.exists() {
                        break p;
                    }
                    n += 1;
                };
                std::fs::copy(&previous, free).context(tr!("The current identity could not be kept"))?;
            }
        }
        std::fs::copy(self.dir().join("identity.json"), &previous).context(tr!("The current identity could not be kept"))?;
        self.save_identity(new)
    }

    /// Swaps the current identity with the earlier one.
    pub fn restore_identity(&self) -> Result<()> {
        let old: Identity = serde_json::from_str(&std::fs::read_to_string(self.previous())?)?;
        self.replace_identity(&old)
    }

    /// Saves a higher level of the identity used by a connection, unless it was replaced meanwhile.
    pub fn save_level(&self, id: &Identity) -> Result<()> {
        if uid(&self.identity()?) == uid(id) {
            self.save_identity(id)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exported(id: &Identity) -> String {
        format!("[Identity]\r\nid=Ja\r\nidentity=\"{}V{}\"\r\nnickname=Kto\u{15b}\r\nphonetic_nickname=\r\n", id.counter(), id.key().to_ts_obfuscated())
    }

    #[test]
    fn exported_file_is_read() {
        let id = Identity::create();
        let read = parse(&exported(&id)).unwrap();
        assert_eq!((uid(&read), read.counter()), (uid(&id), id.counter()));
        assert!(read.level() >= 8);
        let key = id.key().to_ts_obfuscated();
        for bad in ["", "[Identity]\nid=x", "identity=", "identity=\"5V\"", "identity=\"5VAAAA\"", "identity=\"V\"", &format!("identity=\"1V{}\"", &key[..key.len() / 2]), &format!("identity=\"1V{}\"", "A".repeat(200))] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    /// TeamSpeak leaves out the zeros at the start of a key, which happens in one of 256.
    #[test]
    fn keys_starting_with_zeros_are_read() {
        for zeros in 1..4 {
            let mut key = [7; 32];
            key[..zeros].fill(0);
            let id = Identity::new(tsproto_types::crypto::EccKeyPrivP256::from_short(&key).unwrap(), 5);
            assert_eq!(uid(&parse(&exported(&id)).unwrap()), uid(&id), "{zeros}");
        }
    }

    #[test]
    fn no_identity_is_ever_lost() {
        let dir = std::env::temp_dir().join(format!("talkwisp-identity-{}", std::process::id()));
        let store = Store::new(dir.clone());
        let first = store.identity().unwrap();
        assert_eq!(store.identity_state().unwrap(), (uid(&first), false));
        let (second, third) = (Identity::create(), Identity::create());
        store.replace_identity(&second).unwrap();
        assert_eq!(store.identity_state().unwrap(), (uid(&second), true));
        // A connection that still uses the first one must not bring it back.
        store.save_level(&first).unwrap();
        assert_eq!(uid(&store.identity().unwrap()), uid(&second));
        store.restore_identity().unwrap();
        assert_eq!(uid(&store.identity().unwrap()), uid(&first));
        store.restore_identity().unwrap();
        store.replace_identity(&third).unwrap();
        store.replace_identity(&third).unwrap();
        let all: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|f| uid(&serde_json::from_str(&std::fs::read_to_string(f.unwrap().path()).unwrap()).unwrap()))
            .collect();
        for id in [&first, &second, &third] {
            assert!(all.contains(&uid(id)));
        }
        // A damaged file may be the only copy, so it is not replaced.
        std::fs::write(dir.join("identity.json"), "zepsute").unwrap();
        assert!(store.replace_identity(&first).is_err());
        assert_eq!(std::fs::read_to_string(dir.join("identity.json")).unwrap(), "zepsute");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
