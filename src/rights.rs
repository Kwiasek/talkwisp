//! What the server lets us do, so that the interface offers only that.
//!
//! The server sends every client its own permissions after connecting and after each change.
//! People and channels also have hints of their own, see `ClientCan` and `ChannelCan`.

use std::collections::HashMap;

use tsclientlib::{ChannelType, InMessage};

use crate::model::Group;
use crate::perms::Names;

/// Parts of a channel that need a permission each.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fields {
    pub name: bool,
    pub topic: bool,
    pub description: bool,
    pub password: bool,
    pub limit: bool,
    pub talk_power: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rights {
    /// Changing an existing channel.
    pub edit: Fields,
    /// Filling in a new one.
    pub fill: Fields,
    pub browse: bool,
    pub download: bool,
    pub upload: bool,
    pub delete_file: bool,
    pub new_folder: bool,
    pub delete_temporary: bool,
    pub delete_semi_permanent: bool,
    pub delete_permanent: bool,
    pub temporary: bool,
    pub semi_permanent: bool,
    pub permanent: bool,
    pub subchannel: bool,
    pub make_temporary: bool,
    pub make_semi_permanent: bool,
    pub make_permanent: bool,
    pub see_perms: bool,
    pub set_perms: bool,
    pub bans: bool,
    pub unban: bool,
    pub unban_own: bool,
    pub describe: bool,
    pub describe_self: bool,
    pub talker: bool,
    pub avatar: bool,
    /// Powers over groups: zero is none, -1 has no limit.
    pub add_group: i32,
    pub remove_group: i32,
    pub channel_group: i32,
    pub own_add_group: i32,
    pub own_remove_group: i32,
    pub own_channel_group: i32,
    pub kick_channel: bool,
    pub kick_server: bool,
    pub ban: bool,
    pub shift: bool,
    pub server_name: bool,
    pub server_welcome: bool,
    pub server_limit: bool,
    pub server_password: bool,
}

fn enough(power: i32, needed: i32) -> bool {
    power == -1 || (power > 0 && power >= needed)
}

impl Rights {
    fn new(power: impl Fn(&[&str]) -> i32) -> Self {
        let may = |names: &[&str]| power(names) != 0;
        let add = ["i_group_member_add_power", "i_server_group_member_add_power"];
        let remove = ["i_group_member_remove_power", "i_server_group_member_remove_power"];
        let channel = ["i_group_member_add_power", "i_channel_group_member_add_power"];
        let own = |list: [&'static str; 2], own: &[&'static str]| power(&[&list[..], own].concat());
        Self {
            edit: Fields {
                name: may(&["b_channel_modify_name"]),
                topic: may(&["b_channel_modify_topic"]),
                description: may(&["b_channel_modify_description"]),
                password: may(&["b_channel_modify_password"]),
                limit: may(&["b_channel_modify_maxclients"]),
                talk_power: may(&["b_channel_modify_needed_talk_power"]),
            },
            fill: Fields {
                name: true,
                topic: may(&["b_channel_create_with_topic"]),
                description: may(&["b_channel_create_with_description"]),
                password: may(&["b_channel_create_with_password"]),
                limit: may(&["b_channel_create_with_maxclients"]),
                // Set only after the channel exists.
                talk_power: false,
            },
            browse: may(&["i_ft_file_browse_power"]),
            download: may(&["i_ft_file_download_power"]),
            upload: may(&["i_ft_file_upload_power"]),
            delete_file: may(&["i_ft_file_delete_power"]),
            new_folder: may(&["i_ft_directory_create_power"]),
            delete_temporary: may(&["b_channel_delete_temporary"]),
            delete_semi_permanent: may(&["b_channel_delete_semi_permanent"]),
            delete_permanent: may(&["b_channel_delete_permanent"]),
            temporary: may(&["b_channel_create_temporary"]),
            semi_permanent: may(&["b_channel_create_semi_permanent"]),
            permanent: may(&["b_channel_create_permanent"]),
            subchannel: may(&["b_channel_create_child"]),
            make_temporary: may(&["b_channel_modify_make_temporary"]),
            make_semi_permanent: may(&["b_channel_modify_make_semi_permanent"]),
            make_permanent: may(&["b_channel_modify_make_permanent"]),
            see_perms: may(&["b_virtualserver_channel_permission_list"]),
            set_perms: may(&["i_channel_permission_modify_power"]),
            bans: may(&["b_client_ban_list"]),
            unban: may(&["b_client_ban_delete"]),
            unban_own: may(&["b_client_ban_delete_own"]),
            describe: may(&["b_client_modify_description"]),
            describe_self: may(&["b_client_modify_own_description", "b_client_modify_description"]),
            talker: may(&["b_client_set_flag_talker"]),
            avatar: may(&["i_client_max_avatar_filesize"]),
            add_group: power(&add),
            remove_group: power(&remove),
            channel_group: power(&channel),
            own_add_group: own(add, &["i_group_self_add_power", "i_server_group_self_add_power"]),
            own_remove_group: own(remove, &["i_group_self_remove_power", "i_server_group_self_remove_power"]),
            own_channel_group: own(channel, &["i_group_self_add_power", "i_channel_group_self_add_power"]),
            kick_channel: may(&["i_client_kick_from_channel_power"]),
            kick_server: may(&["i_client_kick_from_server_power"]),
            ban: may(&["i_client_ban_power"]),
            shift: may(&["i_client_move_power"]),
            server_name: may(&["b_virtualserver_modify_name"]),
            server_welcome: may(&["b_virtualserver_modify_welcomemessage"]),
            server_limit: may(&["b_virtualserver_modify_maxclients"]),
            server_password: may(&["b_virtualserver_modify_password"]),
        }
    }

    pub fn all() -> Self {
        Self::new(|_| -1)
    }

    #[cfg(any(test, feature = "demo"))]
    pub fn none() -> Self {
        Self::new(|_| 0)
    }

    pub fn create(&self, kind: ChannelType) -> bool {
        match kind {
            ChannelType::Temporary => self.temporary,
            ChannelType::SemiPermanent => self.semi_permanent,
            ChannelType::Permanent => self.permanent,
        }
    }

    pub fn change_to(&self, kind: ChannelType) -> bool {
        match kind {
            ChannelType::Temporary => self.make_temporary,
            ChannelType::SemiPermanent => self.make_semi_permanent,
            ChannelType::Permanent => self.make_permanent,
        }
    }

    pub fn delete(&self, kind: ChannelType) -> bool {
        match kind {
            ChannelType::Temporary => self.delete_temporary,
            ChannelType::SemiPermanent => self.delete_semi_permanent,
            ChannelType::Permanent => self.delete_permanent,
        }
    }

    /// Whether anything in an existing channel of this kind can be changed.
    pub fn edit_any(&self, kind: ChannelType) -> bool {
        let e = self.edit;
        let kinds = [ChannelType::Temporary, ChannelType::SemiPermanent, ChannelType::Permanent];
        e.name || e.topic || e.description || e.password || e.limit || e.talk_power
            || kinds.into_iter().any(|k| k != kind && self.change_to(k))
    }

    pub fn create_any(&self) -> bool {
        self.temporary || self.semi_permanent || self.permanent
    }

    pub fn create_sub(&self) -> bool {
        self.subchannel && self.create_any()
    }

    /// Whether we may give a server group, or take it away if the person `has` it.
    pub fn server_group(&self, g: &Group, has: bool, own: bool) -> bool {
        match (has, own) {
            (false, false) => enough(self.add_group, g.to_add),
            (false, true) => enough(self.own_add_group, g.to_add),
            (true, false) => enough(self.remove_group, g.to_remove),
            (true, true) => enough(self.own_remove_group, g.to_remove),
        }
    }

    pub fn set_channel_group(&self, g: &Group, own: bool) -> bool {
        enough(if own { self.own_channel_group } else { self.channel_group }, g.to_add)
    }

    pub fn server(&self) -> bool {
        self.server_name || self.server_welcome || self.server_limit || self.server_password
    }
}

/// Our permissions as sent by the server; `None` until it sends them.
#[derive(Default)]
pub struct Own(Option<HashMap<u32, i32>>);

impl Own {
    /// Returns whether the message was about our permissions. Later messages carry only changes.
    pub fn add(&mut self, msg: &InMessage) -> bool {
        let InMessage::ClientNeededPermissions(list) = msg else { return false };
        let own = self.0.get_or_insert_default();
        // After a change of groups the server may send the whole list again. Then most of it is
        // already known, and whatever is missing was taken away together with the group.
        let known = list.iter().filter(|p| p.permission_value.is_some_and(|v| own.get(&p.permission_id.0) == Some(&v))).count();
        if list.iter().count() >= 10 && known * 3 >= list.iter().count() {
            own.clear();
        }
        for p in list.iter() {
            own.insert(p.permission_id.0, p.permission_value.unwrap_or(0));
        }
        true
    }

    /// A permission that was not sent is not granted. Without the list, or for a name
    /// this server does not know, the button stays and the server decides.
    pub fn rights(&self, names: &Names) -> Rights {
        let Some(own) = self.0.as_ref().filter(|_| !names.is_empty()) else { return Rights::all() };
        let ids: HashMap<&str, u32> = names.iter().map(|(id, name)| (name.as_str(), *id)).collect();
        Rights::new(|wanted| {
            let mut known = wanted.iter().filter_map(|n| ids.get(n)).peekable();
            if known.peek().is_none() {
                return -1;
            }
            let values: Vec<i32> = known.map(|id| own.get(id).copied().unwrap_or(0)).collect();
            if values.contains(&-1) { -1 } else { values.into_iter().max().unwrap_or(0) }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tsproto_packets::packets::{Direction, Flags, OutPacket, PacketType};

    fn msg(text: &str) -> InMessage {
        let h = OutPacket::new_with_dir(Direction::S2C, Flags::empty(), PacketType::Command);
        InMessage::new(&h.header(), text.as_bytes()).unwrap()
    }

    #[test]
    fn rights_follow_the_server() {
        let names: Names = [
            (1, "b_client_ban_list"), (2, "b_channel_create_temporary"), (3, "i_client_kick_from_server_power"),
            (4, "b_channel_create_permanent"), (5, "i_group_member_add_power"), (6, "i_group_self_add_power"),
            (7, "i_group_member_remove_power"),
        ]
        .map(|(i, n)| (i, n.to_string()))
        .into();
        let mut own = Own::default();
        assert_eq!(own.rights(&names), Rights::all(), "nothing was sent yet");
        assert!(own.add(&msg("notifyclientneededpermissions permid=2 permvalue=1|permid=3 permvalue=-1|permid=6 permvalue=10|permid=1 permvalue=0")));
        assert_eq!(own.rights(&Names::new()), Rights::all(), "names are not known yet");
        let r = own.rights(&names);
        assert!(r.temporary && r.kick_server && r.create_any() && !r.permanent && !r.bans);
        let group = |to_add, to_remove| Group { id: 1, name: String::new(), icon: 0, to_add, to_remove };
        assert!(!r.server_group(&group(5, 5), false, false), "no power over other people");
        assert!(r.server_group(&group(10, 5), false, true) && !r.server_group(&group(11, 5), false, true));
        assert!(!r.server_group(&group(5, 5), true, true), "adding is not removing");
        assert!(r.server_name, "this server did not name such a permission");
        // A change concerns only the listed permissions.
        own.add(&msg("notifyclientneededpermissions permid=1 permvalue=1|permid=4 permvalue=1"));
        own.add(&msg("notifyclientneededpermissions permid=2"));
        let r = own.rights(&names);
        assert!(r.bans && !r.temporary && r.kick_server);
        assert!(!own.add(&msg("notifybanlist banid=1 ip name uid mytsid lastnickname=A created=1 duration=1 invokername=A invokercldbid=2 invokeruid=uA0U7t4PBxdJ5TLnarsOHQh4\\/tY= reason enforcements=0")));
    }

    #[test]
    fn losing_a_group_takes_its_rights() {
        let names: Names = (1..=20).map(|i| (i, if i == 20 { "i_client_ban_power".into() } else { format!("b_{i}") })).collect();
        let list = |ids: std::ops::RangeInclusive<u32>| {
            let part: Vec<_> = ids.map(|i| format!("permid={i} permvalue=1")).collect();
            msg(&format!("notifyclientneededpermissions {}", part.join("|")))
        };
        let mut own = Own::default();
        own.add(&list(1..=12));
        assert!(!own.rights(&names).ban);
        // A group was given: only the additions, then the whole list.
        own.add(&list(13..=20));
        assert!(own.rights(&names).ban);
        own.add(&list(1..=20));
        assert!(own.rights(&names).ban);
        // The group was taken away and the server sent what is left.
        own.add(&list(1..=12));
        assert!(!own.rights(&names).ban);
    }

    #[test]
    fn editing_needs_a_permission_for_something() {
        use ChannelType::*;
        let with = |granted: &'static str| Rights::new(move |n| n.contains(&granted) as i32);
        let r = with("nothing");
        assert!([Temporary, SemiPermanent, Permanent].into_iter().all(|k| !r.edit_any(k) && !r.delete(k)));
        assert!(with("b_channel_modify_topic").edit_any(Permanent));
        // Changing a channel to the kind it already has changes nothing.
        let r = with("b_channel_modify_make_permanent");
        assert!(r.edit_any(Temporary) && !r.edit_any(Permanent));
        let r = with("b_channel_delete_temporary");
        assert!(r.delete(Temporary) && !r.delete(Permanent));
    }

    #[test]
    fn each_file_action_has_its_own_permission() {
        let r = Rights::new(|n| if n == ["i_ft_file_browse_power"] { 10 } else { 0 });
        assert!(r.browse && !r.download && !r.upload && !r.delete_file && !r.new_folder);
    }
}
