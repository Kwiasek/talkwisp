//! Short messages between Talkwisp programs, carried by the TeamSpeak server as plugin messages.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::time::{Duration, Instant};

use base64::prelude::{Engine, BASE64_STANDARD_NO_PAD};
use flate2::{read::DeflateDecoder, write::DeflateEncoder, Compression};
use serde::{Deserialize, Serialize};
use tsclientlib::messages::c2s;
use tsclientlib::{ClientId, InMessage, PluginTargetMode};
use tsproto_packets::packets::OutCommand;

const NAME: &str = "talkwisp";
/// The server limits the length of a message.
const PART: usize = 700;
const MAX_PARTS: usize = 24;
const MAX_TEXT: u64 = 64 * 1024;

/// How the router on the way to the internet treats us; decides whether others can reach us.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Nat {
    /// One public port for everyone, which direct connections need.
    Usual,
    /// Another public port for every recipient, so the port we tell others is wrong.
    Strict,
    /// No address server answered.
    Blocked,
    /// Only one address server answered, or the other program is older.
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Signal {
    /// The sender shares their screen. `share` tells one sharing from the next.
    Live { share: u32 },
    Stop { share: u32 },
    /// The sender has just come to the channel and asks who shares.
    Who,
    /// The sender wants to watch. `call` marks one attempt to connect.
    Join { share: u32, call: u32 },
    Offer { call: u32, sdp: String, #[serde(default)] nat: Nat },
    Answer { call: u32, sdp: String, #[serde(default)] nat: Nat },
    Leave { call: u32 },
    /// No more people can watch.
    Full { call: u32 },
}

/// Splits a message into parts short enough to send.
pub fn pack(signal: &Signal, id: u32) -> Vec<String> {
    let mut z = DeflateEncoder::new(Vec::new(), Compression::best());
    let text = serde_json::to_vec(signal).expect("a message is always valid JSON");
    z.write_all(&text).expect("writing to memory");
    let all = BASE64_STANDARD_NO_PAD.encode(z.finish().expect("writing to memory"));
    let count = all.len().div_ceil(PART);
    all.as_bytes()
        .chunks(PART)
        .enumerate()
        .map(|(i, part)| format!("1;{id};{i};{count};{}", String::from_utf8_lossy(part)))
        .collect()
}

/// The command for the server; without a recipient it goes to everyone in our channel.
pub fn packet(to: Option<u16>, data: &str) -> OutCommand {
    c2s::OutPluginCommandRequestMessage::new(&mut std::iter::once(c2s::OutPluginCommandRequestPart {
        name: NAME.into(),
        data: data.into(),
        target: if to.is_some() { PluginTargetMode::Client } else { PluginTargetMode::CurrentChannel },
        target_client_id: to.map(ClientId),
    }))
}

/// Messages from other Talkwisp programs, with their senders as given by the server.
pub fn read(msg: &InMessage) -> Vec<(u16, &str)> {
    let InMessage::PluginCommand(list) = msg else { return Vec::new() };
    let ours = list.iter().filter(|m| m.name == NAME);
    ours.filter_map(|m| Some((m.invoker_id?.0, m.data.as_ref()))).collect()
}

struct Partial {
    id: u32,
    parts: Vec<Option<String>>,
    since: Instant,
}

/// Joins the parts again. Everything here comes from other people, so nothing is trusted.
#[derive(Default)]
pub struct Parts(HashMap<u16, Partial>);

impl Parts {
    pub fn add(&mut self, from: u16, data: &str) -> Option<Signal> {
        let mut f = data.splitn(5, ';');
        if f.next()? != "1" {
            return None;
        }
        let id: u32 = f.next()?.parse().ok()?;
        let i: usize = f.next()?.parse().ok()?;
        let count: usize = f.next()?.parse().ok()?;
        let part = f.next().filter(|p| p.len() <= PART)?;
        if count == 0 || count > MAX_PARTS || i >= count {
            return None;
        }
        self.0.retain(|_, p| p.since.elapsed() < Duration::from_secs(20));
        // One unfinished message from a person; a new one replaces it.
        let p = self.0.entry(from).or_insert_with(|| Partial { id, parts: vec![None; count], since: Instant::now() });
        if p.id != id || p.parts.len() != count {
            *p = Partial { id, parts: vec![None; count], since: Instant::now() };
        }
        p.parts[i] = Some(part.to_string());
        if p.parts.iter().any(Option::is_none) {
            return None;
        }
        let all: String = self.0.remove(&from)?.parts.into_iter().flatten().collect();
        let mut text = String::new();
        let raw = BASE64_STANDARD_NO_PAD.decode(all).ok()?;
        DeflateDecoder::new(&raw[..]).take(MAX_TEXT).read_to_string(&mut text).ok()?;
        serde_json::from_str(&text).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_messages_survive_in_any_order() {
        let sdp: String = (0..900).map(|i| format!("a=line {}\r\n", i * 7919)).collect();
        let s = Signal::Offer { call: 7, sdp, nat: Nat::Strict };
        let mut list = pack(&s, 3);
        assert!(list.len() > 2 && list.iter().all(|p| p.len() < 750));
        list.reverse();
        let mut parts = Parts::default();
        let last = list.pop().unwrap();
        for p in &list {
            assert_eq!(parts.add(5, p), None);
            assert_eq!(parts.add(6, p), None, "parts of different people do not mix");
        }
        assert_eq!(parts.add(5, &last), Some(s));
    }

    #[test]
    fn messages_have_the_form_the_server_knows() {
        use tsproto_packets::packets::{Direction, Flags, OutPacket, PacketType};
        let text = |p: OutCommand| String::from_utf8(p.0.content().to_vec()).unwrap();
        let one = &pack(&Signal::Live { share: 5 }, 1)[0];
        assert_eq!(text(packet(Some(7), one)), format!("plugincmd name=talkwisp data={} targetmode=2 target=7", one.replace('/', "\\/")));
        assert!(text(packet(None, one)).ends_with(" targetmode=0"));

        let h = OutPacket::new_with_dir(Direction::S2C, Flags::empty(), PacketType::Command);
        let from_server = |name: &str, who: &str| {
            let m = format!("notifyplugincmd name={name} data={}{who}", one.replace('/', "\\/"));
            InMessage::new(&h.header(), m.as_bytes()).unwrap()
        };
        let msg = from_server("talkwisp", " invokerid=9 invokername=Ala");
        let list = read(&msg);
        assert_eq!((list.len(), list[0].0), (1, 9));
        assert_eq!(Parts::default().add(9, list[0].1), Some(Signal::Live { share: 5 }));
        assert!(read(&from_server("other", " invokerid=9")).is_empty());
        assert!(read(&from_server("talkwisp", "")).is_empty(), "nobody knows who sent it");
    }

    #[test]
    fn nonsense_is_ignored() {
        let mut parts = Parts::default();
        for bad in ["", "1", "2;1;0;1;aa", "1;1;0;0;aa", "1;1;5;2;aa", "1;1;0;9999;aa", "1;1;0;1;!!", "1;1;0;1;aaaa", "1;x;0;1;aa"] {
            assert_eq!(parts.add(1, bad), None, "{bad}");
        }
        // A tiny message that unpacks to something huge.
        let mut z = DeflateEncoder::new(Vec::new(), Compression::best());
        z.write_all(&vec![b' '; 8 << 20]).unwrap();
        let bomb = BASE64_STANDARD_NO_PAD.encode(z.finish().unwrap());
        let count = bomb.len().div_ceil(PART);
        for (i, p) in bomb.as_bytes().chunks(PART).enumerate() {
            assert_eq!(parts.add(1, &format!("1;9;{i};{count};{}", String::from_utf8_lossy(p))), None);
        }
    }
}
