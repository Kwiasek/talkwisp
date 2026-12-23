//! Messages kept on disk: one file per conversation, one JSON object per line.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A conversation keeps at least this many messages.
const KEPT: usize = 2000;

pub const CHANNEL: &str = "channel";
pub const SERVER: &str = "server";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    /// Seconds since 1970.
    pub at: i64,
    pub from: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub poke: bool,
    pub text: String,
}

/// The conversations of one server.
pub struct History {
    dir: PathBuf,
}

fn root(data: &Path) -> PathBuf {
    data.join("history")
}

impl History {
    /// `server` is the server's unique ID, which stays the same when its address changes.
    pub fn new(data: &Path, server: &str) -> Self {
        Self { dir: root(data).join(crate::pictures::hash(server.as_bytes())) }
    }

    /// `key` is `CHANNEL`, `SERVER` or the unique ID of a person.
    fn path(&self, key: &str) -> PathBuf {
        self.dir.join(match key {
            CHANNEL | SERVER => format!("{key}.jsonl"),
            // Unique IDs contain characters not allowed in file names.
            _ => format!("{}.jsonl", crate::pictures::hash(key.as_bytes())),
        })
    }

    pub fn add(&self, key: &str, message: &Saved) {
        if let Err(error) = self.try_add(key, message) {
            tracing::warn!(%error, "A message was not saved in the history");
        }
    }

    fn try_add(&self, key: &str, message: &Saved) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        std::fs::OpenOptions::new().create(true).append(true).open(self.path(key))?.write_all(&line)?;
        Ok(())
    }

    /// Oldest first. Drops the oldest messages from a file that grew too long.
    pub fn load(&self, key: &str) -> Vec<Saved> {
        let path = self.path(key);
        let Ok(bytes) = std::fs::read(&path) else { return Vec::new() };
        let text = String::from_utf8_lossy(&bytes);
        // A line cut off by a crash is skipped.
        let mut list: Vec<Saved> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
        if list.len() > KEPT + KEPT / 4 {
            list.drain(..list.len() - KEPT);
            let mut out = Vec::new();
            for m in &list {
                if serde_json::to_writer(&mut out, m).is_ok() {
                    out.push(b'\n');
                }
            }
            if let Err(error) = crate::settings::write_atomic(&path, &out) {
                tracing::warn!(%error, "The history could not be shortened");
            }
        }
        list
    }
}

/// Deletes the history of all servers.
pub fn clear(data: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(root(data)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversations_are_kept_apart_and_survive_damage() {
        let dir = std::env::temp_dir().join(format!("talkwisp-history-{}", std::process::id()));
        let m = |at, text: &str| Saved { at, from: "Łucja".into(), own: at % 2 == 0, poke: false, text: text.into() };
        let (a, b) = (History::new(&dir, "server/a="), History::new(&dir, "server/b="));
        assert!(a.load(CHANNEL).is_empty());
        a.add(CHANNEL, &m(1, "one\nline"));
        a.add("per/son=", &m(2, "[b]private[/b]"));
        a.add(CHANNEL, &m(3, "two"));
        assert_eq!(a.load(CHANNEL), [m(1, "one\nline"), m(3, "two")]);
        assert_eq!(a.load("per/son="), [m(2, "[b]private[/b]")]);
        assert!(b.load(CHANNEL).is_empty() && a.load(SERVER).is_empty());
        let path = a.path(CHANNEL);
        std::fs::OpenOptions::new().append(true).open(&path).unwrap().write_all(b"{\"at\":4,\"fr\n").unwrap();
        a.add(CHANNEL, &m(5, "three"));
        assert_eq!(a.load(CHANNEL).len(), 3);

        for i in 0..KEPT as i64 * 2 {
            a.add(SERVER, &m(i, "x"));
        }
        let list = a.load(SERVER);
        assert_eq!((list.len(), list.last().unwrap().at), (KEPT, KEPT as i64 * 2 - 1));
        assert_eq!(a.load(SERVER), list, "the shortened file holds the same messages");
        clear(&dir).unwrap();
        assert!(a.load(CHANNEL).is_empty());
        clear(&dir).unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }
}
