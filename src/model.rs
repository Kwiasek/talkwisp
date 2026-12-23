//! Snapshot of the server state sent to the interface.

use std::collections::{HashMap, HashSet};

use crate::rights::Rights;
use tsclientlib::{
    data, ChannelPermissionHint, ChannelType, ClientPermissionHint, ClientType, Codec, GroupType,
    MaxClients,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Spacer {
    pub align: char,
    pub text: String,
}

/// Whether the channel can be entered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Entry {
    Open,
    Password,
    Full,
    Denied,
}

#[derive(Clone, Debug)]
pub struct ChannelView {
    pub entry: Entry,
    pub id: u64,
    pub icon: u32,
    /// `None` until the server sends it.
    pub description: Option<String>,
    pub kind: ChannelType,
    pub codec: &'static str,
    pub quality: u8,
    pub max_clients: Option<u16>,
    pub talk_power: i32,
    pub can: ChannelCan,
    pub depth: usize,
    pub name: String,
    pub topic: String,
    pub locked: bool,
    pub spacer: Option<Spacer>,
}

/// What is allowed; without hints from the server everything is shown and the server refuses.
#[derive(Clone, Copy, Debug)]
pub struct ChannelCan {
    pub modify: bool,
    pub delete: bool,
    pub perms: bool,
    pub browse: bool,
    pub download: bool,
    pub upload: bool,
    pub delete_file: bool,
    pub new_folder: bool,
}

impl ChannelCan {
    pub fn all(yes: bool) -> Self {
        Self { modify: yes, delete: yes, perms: yes, browse: yes, download: yes, upload: yes, delete_file: yes, new_folder: yes }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ClientCan {
    pub kick_server: bool,
    pub kick_channel: bool,
    pub ban: bool,
    pub shift: bool,
    pub poke: bool,
    pub write: bool,
    pub whisper: bool,
}

/// Icon next to a nickname, with its caption.
#[derive(Clone, Debug, PartialEq)]
pub struct Badge {
    pub icon: u32,
    pub title: String,
}

#[derive(Clone, Debug)]
pub struct Group {
    pub id: u64,
    pub name: String,
    pub icon: u32,
    /// The power needed to give this group to someone and to take it away.
    pub to_add: i32,
    pub to_remove: i32,
}

#[derive(Clone, Debug)]
pub struct Details {
    pub version: String,
    pub platform: String,
    pub first: String,
    pub last: String,
    pub connections: u32,
}

#[derive(Clone, Debug, Default)]
pub struct ClientView {
    pub uid: String,
    /// Avatar hash; empty when there is none.
    pub avatar: String,
    /// Name of the avatar file on the server.
    pub avatar_file: String,
    pub badges: Vec<Badge>,
    pub server_groups: Vec<Group>,
    pub channel_group: Option<Group>,
    pub description: String,
    pub country: String,
    pub talk_granted: bool,
    pub can: ClientCan,
    pub details: Option<Details>,
    pub id: u16,
    pub channel: u64,
    pub name: String,
    pub mic_muted: bool,
    pub deaf: bool,
    pub away: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub server: String,
    pub icon: u32,
    pub welcome: String,
    pub max_clients: u16,
    pub version: String,
    /// Groups that can be assigned (without the default ones).
    pub server_groups: Vec<Group>,
    pub channel_groups: Vec<Group>,
    pub own: u16,
    pub rights: Rights,
    pub channels: Vec<ChannelView>,
    pub clients: Vec<ClientView>,
}

/// Channels as `(id, depth, name)` and people as `(id, channel, name)`; the first person is us.
#[cfg(test)]
pub fn sample(channels: &[(u64, usize, &str)], clients: &[(u16, u64, &str)]) -> Snapshot {
    let channel = |&(id, depth, name): &(u64, usize, &str)| ChannelView {
        entry: Entry::Open,
        id,
        icon: 0,
        description: None,
        kind: ChannelType::Permanent,
        codec: "",
        quality: 0,
        max_clients: None,
        talk_power: 0,
        can: ChannelCan::all(true),
        depth,
        name: name.into(),
        topic: String::new(),
        locked: false,
        spacer: None,
    };
    Snapshot {
        server: String::new(),
        icon: 0,
        welcome: String::new(),
        max_clients: 0,
        version: String::new(),
        server_groups: Vec::new(),
        channel_groups: Vec::new(),
        own: clients[0].0,
        rights: Rights::none(),
        channels: channels.iter().map(channel).collect(),
        clients: clients.iter().map(|&(id, channel, name)| ClientView { id, channel, name: name.into(), ..Default::default() }).collect(),
    }
}

impl Default for ClientCan {
    fn default() -> Self {
        Self { kick_server: true, kick_channel: true, ban: true, shift: true, poke: true, write: true, whisper: true }
    }
}

/// Spacer channels have names like `[cspacer1]Text`.
pub fn parse_spacer(name: &str) -> Option<Spacer> {
    let (tag, text) = name.strip_prefix('[')?.split_once(']')?;
    let pos = tag.find("spacer")?;
    let align = match &tag[..pos] {
        "" | "l" => 'l',
        "c" => 'c',
        "r" => 'r',
        "*" => '*',
        _ => return None,
    };
    Some(Spacer { align, text: text.to_string() })
}

/// Puts the channels in display order.
///
/// Input: `(id, parent, predecessor)`; the server describes the order as a list
/// in which every channel points to its predecessor. Output: `(id, depth)`.
/// Channels with a broken predecessor or parent go to the end, but are never lost.
pub fn order_channels(input: &[(u64, u64, u64)]) -> Vec<(u64, usize)> {
    let mut children: HashMap<u64, Vec<(u64, u64)>> = HashMap::new();
    for &(id, parent, prev) in input {
        children.entry(parent).or_default().push((id, prev));
    }
    for list in children.values_mut() {
        list.sort_unstable();
        let mut left = std::mem::take(list);
        let mut prev = 0;
        while !left.is_empty() {
            let i = left.iter().position(|c| c.1 == prev).unwrap_or(0);
            let c = left.remove(i);
            prev = c.0;
            list.push(c);
        }
    }

    fn visit(
        parent: u64,
        depth: usize,
        children: &HashMap<u64, Vec<(u64, u64)>>,
        seen: &mut HashSet<u64>,
        out: &mut Vec<(u64, usize)>,
    ) {
        for &(id, _) in children.get(&parent).into_iter().flatten() {
            if seen.insert(id) {
                out.push((id, depth));
                visit(id, depth + 1, children, seen, out);
            }
        }
    }
    let (mut seen, mut out) = (HashSet::new(), Vec::new());
    visit(0, 0, &children, &mut seen, &mut out);
    for &(id, _, _) in input {
        if seen.insert(id) {
            out.push((id, 0));
            visit(id, 1, &children, &mut seen, &mut out);
        }
    }
    out
}

/// Limit for a channel with its subchannels; it may come from one of the parents.
fn family_full(con: &data::Connection, people: &HashMap<u64, usize>, c: &data::Channel) -> bool {
    let (mut top, mut steps) = (c, 0);
    while top.max_family_clients == Some(MaxClients::Inherited) && steps < 100 {
        let Some(parent) = con.channels.get(&top.parent) else { return false };
        (top, steps) = (parent, steps + 1);
    }
    let Some(MaxClients::Limited(limit)) = top.max_family_clients else { return false };
    let inside = |id: u64| {
        let mut id = id;
        for _ in 0..100 {
            if id == top.id.0 {
                return true;
            }
            match con.channels.get(&tsclientlib::ChannelId(id)) {
                Some(c) => id = c.parent.0,
                None => return false,
            }
        }
        false
    };
    let count: usize = people.iter().filter(|(id, _)| inside(**id)).map(|(_, n)| n).sum();
    count >= limit as usize
}

fn entry(con: &data::Connection, people: &HashMap<u64, usize>, c: &data::Channel) -> Entry {
    let here = con.clients.get(&con.own_client).is_some_and(|me| me.channel == c.id);
    let count = people.get(&c.id.0).copied().unwrap_or(0);
    let full = matches!(c.max_clients, Some(MaxClients::Limited(n)) if count >= n as usize);
    if here {
        Entry::Open
    } else if full || family_full(con, people, c) {
        Entry::Full
    } else if c.has_password == Some(true) {
        Entry::Password
    } else if c.permission_hints.is_some_and(|h| !h.contains(ChannelPermissionHint::JOIN)) {
        Entry::Denied
    } else {
        Entry::Open
    }
}

fn day(t: time::OffsetDateTime) -> String {
    format!("{:02}.{:02}.{}", t.day(), u8::from(t.month()), t.year())
}

fn client_view(con: &data::Connection, c: &data::Client) -> ClientView {
    let mut groups: Vec<_> = c.server_groups.iter().filter_map(|g| con.server_groups.get(g)).collect();
    groups.sort_by_key(|g| (g.sort_id, g.id.0));
    let server_groups: Vec<Group> = groups
        .into_iter()
        .map(|g| Group {
                id: g.id.0,
                name: g.name.clone(),
                icon: g.icon.0,
                to_add: g.needed_member_add_power,
                to_remove: g.needed_member_remove_power.unwrap_or(g.needed_member_add_power),
            })
        .collect();
    let channel_group = con
        .channel_groups
        .get(&c.channel_group)
        .map(|g| Group {
                id: g.id.0,
                name: g.name.clone(),
                icon: g.icon.0,
                to_add: g.needed_member_add_power,
                to_remove: g.needed_member_remove_power.unwrap_or(g.needed_member_add_power),
            });
    let badges = channel_group
        .iter()
        .chain(&server_groups)
        .map(|g| Badge { icon: g.icon, title: g.name.clone() })
        .chain([Badge { icon: c.icon.0, title: tr!("Personal icon").into() }])
        .filter(|b| b.icon != 0)
        .collect();
    ClientView {
        id: c.id.0,
        channel: c.channel.0,
        name: c.name.to_string(),
        mic_muted: c.input_muted || !c.input_hardware_enabled,
        deaf: c.output_muted || !c.output_hardware_enabled,
        away: c.away_message.as_ref().map(|m| m.to_string()),
        uid: c.uid.as_ref().map(|u| u.to_string()).unwrap_or_default(),
        avatar: c.avatar_hash.clone(),
        avatar_file: c.uid.as_ref().map(|u| format!("/avatar_{}", u.as_avatar())).unwrap_or_default(),
        badges,
        server_groups,
        channel_group,
        description: c.description.clone(),
        country: c.country_code.clone(),
        talk_granted: c.talk_power_granted,
        can: c.permission_hints.map_or_else(ClientCan::default, |h| ClientCan {
            kick_server: h.contains(ClientPermissionHint::KICK_SERVER),
            kick_channel: h.contains(ClientPermissionHint::KICK_CHANNEL),
            ban: h.contains(ClientPermissionHint::BAN),
            shift: h.contains(ClientPermissionHint::MOVE_CLIENT),
            poke: h.contains(ClientPermissionHint::POKE),
            write: h.contains(ClientPermissionHint::PRIVATE_MESSAGE),
            whisper: h.contains(ClientPermissionHint::WHISPER),
        }),
        details: c.optional_data.as_ref().map(|d| Details {
            // The build number in brackets tells people nothing.
            version: client_version(&d.version),
            platform: d.platform.clone(),
            first: day(d.created),
            last: day(d.last_connected),
            connections: d.connections_total,
        }),
    }
}

pub fn snapshot(con: &data::Connection) -> Snapshot {
    let raw: Vec<_> = con.channels.values().map(|c| (c.id.0, c.parent.0, c.order.0)).collect();
    let by_id: HashMap<u64, &data::Channel> = con.channels.values().map(|c| (c.id.0, c)).collect();
    let mut people: HashMap<u64, usize> = HashMap::new();
    for c in con.clients.values().filter(|c| c.client_type == ClientType::Normal) {
        *people.entry(c.channel.0).or_default() += 1;
    }
    let channels = order_channels(&raw)
        .into_iter()
        .map(|(id, depth)| {
            let c = by_id[&id];
            ChannelView {
                entry: entry(con, &people, c),
                id,
                icon: c.icon.map_or(0, |i| i.0),
                description: c.optional_data.as_ref().map(|d| d.description.clone()),
                kind: c.channel_type,
                codec: match c.codec {
                    Codec::OpusVoice => "Opus Voice",
                    Codec::OpusMusic => "Opus Music",
                    Codec::CeltMono => "CELT Mono",
                    _ => "Speex",
                },
                quality: c.codec_quality.unwrap_or(0),
                max_clients: match c.max_clients {
                    Some(MaxClients::Limited(n)) => Some(n),
                    _ => None,
                },
                talk_power: c.needed_talk_power.unwrap_or(0),
                can: c.permission_hints.map_or(ChannelCan::all(true), |h| ChannelCan {
                    perms: h.contains(ChannelPermissionHint::MODIFY_PERMISSIONS),
                    browse: h.contains(ChannelPermissionHint::FILE_BROWSE),
                    download: h.contains(ChannelPermissionHint::FILE_DOWNLOAD),
                    upload: h.contains(ChannelPermissionHint::FILE_UPLOAD),
                    delete_file: h.contains(ChannelPermissionHint::FILE_DELETE),
                    new_folder: h.contains(ChannelPermissionHint::FILE_DIRECTORY_CREATE),
                    modify: h.contains(ChannelPermissionHint::MODIFY),
                    delete: h.intersects(ChannelPermissionHint::DELETE | ChannelPermissionHint::FORCE_DELETE),
                }),
                depth,
                name: c.name.to_string(),
                topic: c.topic.as_ref().map(|t| t.to_string()).unwrap_or_default(),
                locked: c.has_password.unwrap_or(false),
                spacer: if depth == 0 { parse_spacer(&c.name) } else { None },
            }
        })
        .collect();
    let mut clients: Vec<_> = con
        .clients
        .values()
        .filter(|c| c.client_type == ClientType::Normal)
        .collect();
    // As usual on TS: higher talk power first, then alphabetically.
    clients.sort_by_key(|c| (-(c.talk_power as i64), c.name.to_lowercase()));
    let clients = clients
        .into_iter()
        .map(|c| client_view(con, c))
        .collect();
    let mut server_groups: Vec<_> = con
        .server_groups
        .values()
        .filter(|g| g.group_type == GroupType::Regular && g.id != con.server.default_server_group)
        .collect();
    server_groups.sort_by_key(|g| (g.sort_id, g.id.0));
    let mut channel_groups: Vec<_> =
        con.channel_groups.values().filter(|g| g.group_type == GroupType::Regular).collect();
    channel_groups.sort_by_key(|g| (g.sort_id, g.id.0));
    Snapshot {
        server: con.server.name.to_string(),
        icon: con.server.icon.0,
        welcome: con.server.welcome_message.clone(),
        max_clients: con.server.max_clients,
        version: con.server.version.split(" [").next().unwrap_or_default().to_string(),
        server_groups: server_groups
            .into_iter()
            .map(|g| Group {
                id: g.id.0,
                name: g.name.clone(),
                icon: g.icon.0,
                to_add: g.needed_member_add_power,
                to_remove: g.needed_member_remove_power.unwrap_or(g.needed_member_add_power),
            })
            .collect(),
        channel_groups: channel_groups
            .into_iter()
            .map(|g| Group {
                id: g.id.0,
                name: g.name.clone(),
                icon: g.icon.0,
                to_add: g.needed_member_add_power,
                to_remove: g.needed_member_remove_power.unwrap_or(g.needed_member_add_power),
            })
            .collect(),
        own: con.own_client.0,
        rights: Rights::all(),
        channels,
        clients,
    }
}

/// The library introduces the program as "3.?.?", a version every server accepts.
/// Servers check its signature, so the number itself cannot be changed.
fn client_version(raw: &str) -> String {
    raw.split(" [").next().unwrap_or_default().replace("3.?.?", "3.x")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_versions_are_readable() {
        assert_eq!(client_version("3.?.? [Build: 5680278000]"), "3.x");
        assert_eq!(client_version("3.6.2 [Build: 1690976575]"), "3.6.2");
    }

    #[test]
    fn channels_follow_predecessor_chain() {
        // 1 -> 3 -> 2 at the top; 5 -> 4 inside 3
        let input = [(2, 0, 3), (1, 0, 0), (3, 0, 1), (4, 3, 5), (5, 3, 0)];
        assert_eq!(order_channels(&input), [(1, 0), (3, 0), (5, 1), (4, 1), (2, 0)]);
    }

    #[test]
    fn broken_links_never_lose_channels_or_loop() {
        // missing predecessor, missing parent and a cycle of parents
        let input = [(1, 0, 99), (2, 77, 0), (3, 4, 0), (4, 3, 0)];
        let mut ids: Vec<_> = order_channels(&input).iter().map(|c| c.0).collect();
        ids.sort();
        assert_eq!(ids, [1, 2, 3, 4]);
    }

    #[test]
    fn spacers() {
        let s = |a, t: &str| Some(Spacer { align: a, text: t.into() });
        assert_eq!(parse_spacer("[cspacer0]Gry"), s('c', "Gry"));
        assert_eq!(parse_spacer("[*spacer12]-"), s('*', "-"));
        assert_eq!(parse_spacer("[spacer]x"), s('l', "x"));
        assert_eq!(parse_spacer("[AFK] pokój"), None);
        assert_eq!(parse_spacer("Lobby"), None);
    }
}
