//! Commands that change the server: people, groups, channels and permissions.

use std::borrow::Cow;

use anyhow::{anyhow, Result};
use tsclientlib::data::{self, ChannelOptions};
use tsclientlib::messages::c2s;
use tsclientlib::prelude::*;
use tsclientlib::{ChannelGroupId, ChannelId, ChannelType, ClientId, MaxClients, Reason, ServerGroupId};
use tsproto_packets::packets::OutCommand;

#[derive(Clone, Debug)]
pub enum Admin {
    Poke { id: u16, text: String },
    Kick { id: u16, server: bool, reason: String },
    /// A ban without a duration is permanent.
    Ban { id: u16, seconds: Option<i64>, reason: String },
    MoveClient { id: u16, channel: u64 },
    ServerGroup { id: u16, group: u64, on: bool },
    ChannelGroup { id: u16, group: u64 },
    TalkPower { id: u16, on: bool },
    Describe { id: u16, text: String },
    SaveChannel { id: Option<u64>, parent: u64, form: ChannelForm },
    DeleteChannel(u64),
    /// Without a value the permission is removed.
    ChannelPerm { channel: u64, name: String, value: Option<i32> },
    SaveServer(ServerForm),
    UseKey(String),
    Unban(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ChannelForm {
    pub name: String,
    pub topic: String,
    /// `None` when the server did not reveal the description, so it must not be overwritten.
    pub description: Option<String>,
    pub password: Password,
    pub kind: ChannelType,
    pub max_clients: Option<u16>,
    pub talk_power: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Password {
    Keep,
    Remove,
    Set(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerForm {
    pub name: String,
    pub welcome: String,
    pub password: Password,
    pub max_clients: u16,
}

fn changed<'a>(new: &'a str, old: &str) -> Option<Cow<'a, str>> {
    (new != old).then(|| new.into())
}

/// `None` means nothing changed. Only changed fields are sent,
/// because each of them needs its own permission on the server.
pub fn command(state: &data::Connection, cmd: &Admin) -> Result<Option<OutCommand>> {
    let client = |id: &u16| {
        state.clients.get(&ClientId(*id)).ok_or_else(|| anyhow!(tr!("This person is no longer on the server")))
    };
    let channel = |id: &u64| {
        state.channels.get(&ChannelId(*id)).ok_or_else(|| anyhow!(tr!("This channel no longer exists")))
    };
    Ok(Some(match cmd {
        Admin::Poke { id, text } => client(id)?.poke(text),
        Admin::Kick { id, server, reason } => {
            let from = if *server { Reason::KickServer } else { Reason::KickChannel };
            let mut part = client(id)?.kick(from);
            if !reason.is_empty() {
                part = part.set_reason_message(reason);
            }
            part.to_packet()
        }
        Admin::Ban { id, seconds, reason } => c2s::OutBanClientMessage::new(&mut std::iter::once(
            c2s::OutBanClientPart {
                client_id: client(id)?.id,
                time: seconds.map(time::Duration::seconds),
                ban_reason: (!reason.is_empty()).then(|| reason.as_str().into()),
            },
        )),
        Admin::MoveClient { id, channel: to } => {
            client(id)?.client_move(channel(to)?.id).to_packet()
        }
        Admin::ServerGroup { id, group, on: true } => client(id)?.add_server_group(ServerGroupId(*group)),
        Admin::ServerGroup { id, group, .. } => client(id)?.remove_server_group(ServerGroupId(*group)),
        Admin::ChannelGroup { id, group } => {
            let c = client(id)?;
            c2s::OutSetClientChannelGroupMessage::new(&mut std::iter::once(
                c2s::OutSetClientChannelGroupPart {
                    channel_group: ChannelGroupId(*group),
                    channel_id: c.channel,
                    client_db_id: c.database_id,
                },
            ))
        }
        Admin::TalkPower { id, on } => client(id)?.edit().set_talk_power_granted(*on).to_packet(),
        Admin::Describe { id, text } => client(id)?.edit().set_description(text).to_packet(),
        Admin::SaveChannel { id: None, parent, form } => {
            let mut o = ChannelOptions::new(&form.name).channel_type(form.kind);
            if *parent != 0 {
                o = o.parent_id(channel(parent)?.id);
            }
            if !form.topic.is_empty() {
                o = o.topic(&form.topic);
            }
            if let Some(d) = form.description.as_deref().filter(|d| !d.is_empty()) {
                o = o.description(d);
            }
            if let Password::Set(p) = &form.password {
                o = o.password(p);
            }
            if let Some(n) = form.max_clients {
                o = o.max_clients(MaxClients::Limited(n));
            }
            state.server.add_channel(o)
        }
        Admin::SaveChannel { id: Some(id), form, .. } => {
            let c = channel(id)?;
            let mut part = c.edit();
            if let Some(name) = changed(&form.name, &c.name) {
                part.name = Some(name);
            }
            part.topic = changed(&form.topic, c.topic.as_deref().unwrap_or_default());
            let old = c.optional_data.as_ref().map_or("", |d| &d.description);
            part.description = form.description.as_deref().and_then(|d| changed(d, old));
            match &form.password {
                Password::Keep => {}
                Password::Remove => part = part.set_password(None),
                Password::Set(p) => part = part.set_password(Some(p)),
            }
            if form.kind != c.channel_type {
                part = part.set_channel_type(form.kind);
            }
            let limit = form.max_clients.map_or(MaxClients::Unlimited, MaxClients::Limited);
            if limit != c.max_clients.clone().unwrap_or(MaxClients::Unlimited) {
                part = part.set_max_clients(limit);
            }
            if form.talk_power != c.needed_talk_power.unwrap_or(0) {
                part.needed_talk_power = Some(form.talk_power);
            }
            let same = part.name.is_none()
                && part.topic.is_none()
                && part.description.is_none()
                && part.has_password.is_none()
                && part.password.is_none()
                && part.is_permanent.is_none()
                && part.is_semi_permanent.is_none()
                && part.max_clients.is_none()
                && part.is_max_clients_unlimited.is_none()
                && part.needed_talk_power.is_none();
            if same {
                return Ok(None);
            }
            part.to_packet()
        }
        Admin::DeleteChannel(id) => c2s::OutChannelDeleteMessage::new(&mut std::iter::once(
            c2s::OutChannelDeletePart { channel_id: channel(id)?.id, force: true },
        )),
        Admin::ChannelPerm { channel: id, name, value: Some(v) } => {
            channel(id)?.add_perm(*v).set_permission_name(name).to_packet()
        }
        Admin::ChannelPerm { channel: id, name, value: None } => {
            channel(id)?.del_perm().set_permission_name(name).to_packet()
        }
        Admin::SaveServer(form) => {
            let s = &state.server;
            let mut part = s.edit();
            let mut same = true;
            if form.name != s.name {
                (part, same) = (part.set_name(&form.name), false);
            }
            if form.welcome != s.welcome_message {
                (part, same) = (part.set_welcome_message(&form.welcome), false);
            }
            if form.max_clients != s.max_clients {
                (part, same) = (part.set_max_clients(form.max_clients), false);
            }
            match &form.password {
                Password::Keep => {}
                Password::Remove => (part, same) = (part.set_password(None), false),
                Password::Set(p) => (part, same) = (part.set_password(Some(p)), false),
            }
            if same {
                return Ok(None);
            }
            part.to_packet()
        }
        Admin::Unban(id) => c2s::OutBanDelMessage::new(&mut std::iter::once(c2s::OutBanDelPart { ban_id: *id })),
        Admin::UseKey(key) => c2s::OutPrivilegeKeyUseMessage::new(&mut std::iter::once(
            c2s::OutPrivilegeKeyUsePart { token: key.as_str().into() },
        )),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::snapshot;
    use crate::perms;
    use tsclientlib::InMessage;
    use tsproto_packets::packets::{Direction, Flags, OutPacket, PacketType};

    fn msg(text: &str) -> InMessage {
        let h = OutPacket::new_with_dir(Direction::S2C, Flags::empty(), PacketType::Command);
        InMessage::new(&h.header(), text.as_bytes()).unwrap()
    }

    /// Server state built from messages in the protocol's own format.
    fn server() -> data::Connection {
        let InMessage::InitServer(init) = msg(concat!(
            r"initserver virtualserver_name=Test virtualserver_welcomemessage=Hej virtualserver_platform=Linux ",
            r"virtualserver_version=3.13.7\s[Build:\s1] virtualserver_maxclients=32 virtualserver_created=1571572631 ",
            r"virtualserver_codec_encryption_mode=2 virtualserver_hostmessage virtualserver_hostmessage_mode=0 ",
            r"virtualserver_default_server_group=8 virtualserver_default_channel_group=8 virtualserver_hostbanner_url ",
            r"virtualserver_hostbanner_gfx_url virtualserver_hostbanner_gfx_interval=0 ",
            r"virtualserver_priority_speaker_dimm_modificator=-18.0000 virtualserver_id=1 virtualserver_hostbutton_tooltip ",
            r"virtualserver_hostbutton_url virtualserver_hostbutton_gfx_url virtualserver_name_phonetic ",
            r"virtualserver_ip=0.0.0.0 virtualserver_ask_for_privilegekey=0 virtualserver_hostbanner_mode=0 ",
            r"virtualserver_channel_temp_delete_delay_default=0 virtualserver_nickname client_nickname=Ja ",
            r"client_version=3.6.2 client_platform=Windows client_input_muted=0 client_output_muted=0 ",
            r"client_outputonly_muted=0 client_input_hardware=1 client_output_hardware=1 client_default_channel ",
            r"client_default_channel_password client_server_password client_meta_data client_version_sign ",
            r"client_security_hash client_key_offset=354 client_away=0 client_away_message client_nickname_phonetic ",
            r"client_default_token client_badges client_myteamspeak_id client_integrations client_active_integrations_info ",
            r"client_myteamspeak_avatar client_signed_badges acn=Ja aclid=2 pv=7 client_talk_power=75 ",
            r"client_needed_serverquery_view_power=75 virtualserver_icon_id=0",
        )) else {
            panic!()
        };
        let key = tsclientlib::Identity::create().key().to_pub();
        let mut con = data::Connection::new(key, &init);
        for m in [
            concat!(
                r"notifyservergrouplist sgid=6 name=Server\sAdmin type=1 iconid=300 savedb=1 sortid=0 namemode=0 ",
                r"n_modifyp=75 n_member_addp=75 n_member_removep=75|sgid=8 name=Guest type=1 iconid=0 savedb=0 ",
                r"sortid=0 namemode=0 n_modifyp=75 n_member_addp=0 n_member_removep=0",
            ),
            concat!(
                r"notifychannelgrouplist cgid=5 name=Channel\sAdmin type=1 iconid=100 savedb=1 sortid=0 ",
                r"namemode=0 n_modifyp=75 n_member_addp=50 n_member_removep=50",
            ),
            concat!(
                r"channellist cid=1 cpid=0 channel_name=Lobby channel_topic=Temat channel_codec=4 ",
                r"channel_codec_quality=6 channel_maxclients=-1 channel_maxfamilyclients=-1 channel_order=0 ",
                r"channel_flag_permanent=1 channel_flag_semi_permanent=0 channel_flag_default=1 ",
                r"channel_flag_password=0 channel_codec_latency_factor=1 channel_codec_is_unencrypted=1 ",
                r"channel_delete_delay=0 channel_flag_maxclients_unlimited=1 channel_flag_maxfamilyclients_unlimited=0 ",
                r"channel_flag_maxfamilyclients_inherited=1 channel_needed_talk_power=0 channel_forced_silence=0 ",
                r"channel_name_phonetic channel_icon_id=0 channel_flag_private=0",
            ),
            concat!(
                r"notifycliententerview cfid=0 ctid=1 reasonid=2 clid=5 ",
                r"client_unique_identifier=AQIDBAUGBwgJCgsMDQ4PEBESExQ= client_nickname=Olek client_input_muted=0 ",
                r"client_output_muted=0 client_outputonly_muted=0 client_input_hardware=1 client_output_hardware=1 ",
                r"client_meta_data client_is_recording=0 client_database_id=77 client_channel_group_id=5 ",
                r"client_servergroups=6,8 client_away=0 client_away_message client_type=0 ",
                r"client_flag_avatar=d41d8cd98f00b204e9800998ecf8427e client_talk_power=75 client_talk_request=0 ",
                r"client_talk_request_msg client_description=Hej client_is_talker=0 client_is_priority_speaker=0 ",
                r"client_unread_messages=0 client_nickname_phonetic client_needed_serverquery_view_power=75 ",
                r"client_icon_id=0 client_is_channel_commander=0 client_country=PL ",
                r"client_channel_group_inherited_channel_id=1 client_badges client_myteamspeak_id client_integrations ",
                r"client_myteamspeak_avatar client_signed_badges",
            ),
        ] {
            con.handle_command(&msg(m)).unwrap();
        }
        con
    }

    fn text(con: &data::Connection, a: Admin) -> String {
        let p = command(con, &a).unwrap().expect("polecenie");
        String::from_utf8(p.0.content().to_vec()).unwrap()
    }

    #[test]
    fn groups_become_badges() {
        let s = snapshot(&server());
        let c = &s.clients[0];
        let badges: Vec<_> = c.badges.iter().map(|b| (b.icon, b.title.as_str())).collect();
        assert_eq!(badges, [(100, "Channel Admin"), (300, "Server Admin")]);
        assert_eq!(c.avatar_file, "/avatar_abacadaeafagahaiajakalamanaoapbabbbcbdbe");
        assert_eq!((c.description.as_str(), c.country.as_str()), ("Hej", "PL"));
        // The default group cannot be assigned.
        assert_eq!(s.server_groups.iter().map(|g| g.id).collect::<Vec<_>>(), [6]);
    }

    #[test]
    fn channel_entry_states() {
        use crate::model::Entry;
        let mut con = server();
        let id = ChannelId(1);
        let state = |con: &data::Connection| snapshot(con).channels[0].entry;
        // There is one person there, Olek.
        assert_eq!(state(&con), Entry::Open);
        let set = |con: &mut data::Connection, f: fn(&mut data::Channel)| f(con.channels.get_mut(&id).unwrap());
        set(&mut con, |c| c.permission_hints = Some(tsclientlib::ChannelPermissionHint::empty()));
        assert_eq!(state(&con), Entry::Denied);
        set(&mut con, |c| c.permission_hints = Some(tsclientlib::ChannelPermissionHint::JOIN));
        assert_eq!(state(&con), Entry::Open);
        set(&mut con, |c| c.has_password = Some(true));
        assert_eq!(state(&con), Entry::Password);
        set(&mut con, |c| c.max_clients = Some(MaxClients::Limited(2)));
        assert_eq!(state(&con), Entry::Password);
        set(&mut con, |c| c.max_clients = Some(MaxClients::Limited(1)));
        assert_eq!(state(&con), Entry::Full);
        set(&mut con, |c| {
            c.max_clients = Some(MaxClients::Unlimited);
            c.max_family_clients = Some(MaxClients::Limited(1));
        });
        assert_eq!(state(&con), Entry::Full);
        // We are already in our own channel.
        con.own_client = ClientId(5);
        assert_eq!(state(&con), Entry::Open);
    }

    #[test]
    fn description_arrives_later() {
        let mut con = server();
        assert_eq!(snapshot(&con).channels[0].description, None);
        con.handle_command(&msg(r"notifychanneledited cid=1 reasonid=10 channel_description=Zasady\nBądź\smiły")).unwrap();
        assert_eq!(snapshot(&con).channels[0].description.as_deref(), Some("Zasady\nBądź miły"));
        con.handle_command(&msg("notifychanneldescriptionchanged cid=1")).unwrap();
        assert_eq!(snapshot(&con).channels[0].description, None);
    }

    #[test]
    fn people_commands() {
        let con = server();
        let kick = text(&con, Admin::Kick { id: 5, server: true, reason: "za spam".into() });
        assert!(kick.starts_with("clientkick ") && kick.contains("clid=5") && kick.contains("reasonid=5"), "{kick}");
        assert!(kick.contains(r"reasonmsg=za\sspam"), "{kick}");
        let kick = text(&con, Admin::Kick { id: 5, server: false, reason: String::new() });
        assert!(kick.contains("reasonid=4") && !kick.contains("reasonmsg"), "{kick}");
        let ban = text(&con, Admin::Ban { id: 5, seconds: Some(3600), reason: "x".into() });
        assert!(ban.starts_with("banclient ") && ban.contains("clid=5") && ban.contains("time=3600"), "{ban}");
        let ban = text(&con, Admin::Ban { id: 5, seconds: None, reason: String::new() });
        assert!(!ban.contains("time="), "{ban}");
        assert_eq!(text(&con, Admin::Unban(7)), "bandel banid=7");
        let g = text(&con, Admin::ServerGroup { id: 5, group: 6, on: false });
        assert!(g.starts_with("servergroupdelclient ") && g.contains("sgid=6") && g.contains("cldbid=77"), "{g}");
        let g = text(&con, Admin::ChannelGroup { id: 5, group: 5 });
        assert!(g.starts_with("setclientchannelgroup ") && g.contains("cid=1") && g.contains("cldbid=77"), "{g}");
        assert!(command(&con, &Admin::Poke { id: 99, text: "x".into() }).is_err());
    }

    fn form() -> ChannelForm {
        ChannelForm {
            name: "Lobby".into(),
            topic: "Temat".into(),
            description: None,
            password: Password::Keep,
            kind: ChannelType::Permanent,
            max_clients: None,
            talk_power: 0,
        }
    }

    #[test]
    fn channel_edit_sends_only_changes() {
        let con = server();
        let save = |form| Admin::SaveChannel { id: Some(1), parent: 0, form };
        assert!(command(&con, &save(form())).unwrap().is_none());
        assert_eq!(text(&con, save(ChannelForm { topic: "Nowy".into(), ..form() })), "channeledit cid=1 channel_topic=Nowy");
        let t = text(&con, save(ChannelForm { password: Password::Remove, ..form() }));
        assert!(t.contains("channel_flag_password=0"), "{t}");
        let t = text(&con, save(ChannelForm { max_clients: Some(5), ..form() }));
        assert!(t.contains("channel_maxclients=5") && t.contains("channel_flag_maxclients_unlimited=0"), "{t}");
        let t = text(&con, Admin::SaveChannel { id: None, parent: 1, form: form() });
        assert!(t.starts_with("channelcreate ") && t.contains("cpid=1") && t.contains("channel_flag_permanent=1"), "{t}");
    }

    #[test]
    fn server_edit_sends_only_changes() {
        let con = server();
        let form = ServerForm { name: "Test".into(), welcome: "Hej".into(), password: Password::Keep, max_clients: 32 };
        assert!(command(&con, &Admin::SaveServer(form.clone())).unwrap().is_none());
        let t = text(&con, Admin::SaveServer(ServerForm { name: "Nowy".into(), ..form }));
        assert_eq!(t, "serveredit virtualserver_name=Nowy");
    }

    #[test]
    fn permission_names_and_values() {
        let names = perms::names(&msg(concat!(
            "notifypermissionlist group_id_end=0|group_id_end=7|permname=b_pierwsze permdesc=A|",
            "permname=i_channel_needed_join_power permdesc=B",
        )));
        assert_eq!((names[&1].as_str(), names[&2].as_str()), ("b_pierwsze", "i_channel_needed_join_power"));
        let m = msg("notifychannelpermlist cid=1 permid=2 permvalue=50 permnegated=0 permskip=0|permid=9 permvalue=1 permnegated=0 permskip=0");
        let (id, list) = perms::channel(&m, &names).unwrap();
        assert_eq!((id, list[0].name.as_str(), list[0].value, list[1].name.as_str()), (1, "i_channel_needed_join_power", 50, "#9"));
        let con = server();
        let t = text(&con, Admin::ChannelPerm { channel: 1, name: "i_channel_needed_join_power".into(), value: Some(50) });
        assert!(t.starts_with("channeladdperm ") && t.contains("permsid=i_channel_needed_join_power") && t.contains("permvalue=50"), "{t}");
    }
}
