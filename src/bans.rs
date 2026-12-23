//! The ban list.

use tsclientlib::InMessage;

#[derive(Clone, Debug, PartialEq)]
pub struct BanView {
    /// Banning a person usually creates several entries: for the identity and for the IP address.
    pub ids: Vec<u32>,
    pub who: String,
    pub reason: String,
    pub by: String,
    pub until: String,
    pub ips: Vec<String>,
    created: i64,
}

pub fn moment(t: time::OffsetDateTime) -> String {
    let t = time::UtcOffset::current_local_offset().map_or(t, |o| t.to_offset(o));
    format!("{:02}.{:02}.{} {:02}:{:02}", t.day(), u8::from(t.month()), t.year(), t.hour(), t.minute())
}

/// Adds entries from a message; the server may split a long list into several.
pub fn add(list: &mut Vec<BanView>, msg: &InMessage) {
    let InMessage::BanList(bans) = msg else { return };
    for b in bans.iter() {
        let created = b.created.unix_timestamp();
        let ip = Some(b.ip.clone()).filter(|i| !i.is_empty());
        let same = list.iter_mut().find(|x| {
            !b.last_nickname.is_empty()
                && x.who == b.last_nickname
                && x.by == b.invoker_name
                && x.reason == b.reason
                && (x.created - created).abs() <= 1
        });
        if let Some(x) = same {
            x.ids.push(b.ban_id);
            x.ips.extend(ip);
            continue;
        }
        let who = [&b.last_nickname, &b.name, &b.ip]
            .into_iter()
            .find(|s| !s.is_empty())
            .cloned()
            .unwrap_or_else(|| b.uid.to_string());
        list.push(BanView {
            ids: vec![b.ban_id],
            who,
            reason: b.reason.clone(),
            by: b.invoker_name.clone(),
            until: if b.duration.is_zero() {
                tr!("permanent").into()
            } else {
                b.created.checked_add(b.duration).map_or(tr!("permanent").into(), |t| trf!("until {time}", time = moment(t)))
            },
            ips: ip.into_iter().collect(),
            created,
        });
    }
}

#[cfg(feature = "demo")]
pub fn demo() -> Vec<BanView> {
    let ban = |id: u32, who: &str, reason: &str, until: &str, ip: &str| BanView {
        ids: vec![id, id + 1],
        who: who.into(),
        reason: reason.into(),
        by: "Tester".into(),
        until: until.into(),
        ips: vec![ip.into()],
        created: 0,
    };
    vec![
        ban(1, "Noisemaker", "Shouting in the channel", "until 24.12.2026 13:20", "203.0.113.7"),
        ban(3, "Spamer", "", tr!("permanent"), "198.51.100.20"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsproto_packets::packets::{Direction, Flags, OutPacket, PacketType};

    #[test]
    fn entries_without_ip_are_read_and_joined() {
        let entry = |id, ip: &str, uid: &str, nick: &str, created: i64, duration| {
            format!(
                r"banid={id} {ip} name {uid} mytsid lastnickname={nick} created={created} duration={duration} invokername=Admin invokercldbid=2 invokeruid=uA0U7t4PBxdJ5TLnarsOHQh4\/tY= reason=za\sspam enforcements=0"
            )
        };
        let text = [
            entry(3, "ip", r"uid=b+P0CqXms5I0C+A66HZ4Sbu\/PNw=", "Olek", 1_700_000_000, 3600),
            entry(4, "ip=192.0.2.1", "uid", "Olek", 1_700_000_000, 3600),
            entry(9, r"ip=10\\.0\\..*", "uid", "", 1_700_000_500, 0),
        ]
        .join("|");
        let h = OutPacket::new_with_dir(Direction::S2C, Flags::empty(), PacketType::Command);
        let msg = InMessage::new(&h.header(), format!("notifybanlist {text}").as_bytes()).unwrap();
        let mut list = Vec::new();
        add(&mut list, &msg);
        assert_eq!(list.len(), 2);
        assert_eq!((list[0].ids.as_slice(), list[0].who.as_str()), ([3, 4].as_slice(), "Olek"));
        assert_eq!((list[0].ips.as_slice(), list[0].reason.as_str()), (["192.0.2.1".to_string()].as_slice(), "za spam"));
        assert!(list[0].until.starts_with("until 1"), "{}", list[0].until);
        assert_eq!((list[1].who.as_str(), list[1].until.as_str()), (r"10\.0\..*", "permanent"));
    }
}
