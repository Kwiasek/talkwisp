//! Names of channel permissions and readable refusal messages.

use std::collections::HashMap;

use tsclientlib::{CommandError, InMessage, Permission, TsError};

/// The most commonly set channel permissions.
pub const COMMON: [(&str, &str); 9] = [
    ("i_channel_needed_join_power", key!("Join channel")),
    ("i_channel_needed_subscribe_power", key!("See people in the channel")),
    ("i_channel_needed_description_view_power", key!("Read description")),
    ("i_channel_needed_modify_power", key!("Edit channel")),
    ("i_channel_needed_delete_power", key!("Channel deletion")),
    ("i_channel_needed_permission_modify_power", key!("Change channel permissions")),
    ("i_ft_needed_file_browse_power", key!("Browse files")),
    ("i_ft_needed_file_download_power", key!("Download files")),
    ("i_ft_needed_file_upload_power", key!("Upload files")),
];

pub type Names = HashMap<u32, String>;

/// The server first sends group boundaries, then the permissions numbered from 1.
pub fn names(msg: &InMessage) -> Names {
    let InMessage::PermList(list) = msg else { return Names::new() };
    list.iter()
        .filter_map(|p| Some((p.permission_id, p.permission_name.clone()?)))
        .enumerate()
        .map(|(i, (id, name))| (id.map_or(i as u32 + 1, |p| p.0), name))
        .collect()
}

pub fn name(names: &Names, id: Permission) -> String {
    names.get(&id.0).cloned().unwrap_or_else(|| format!("#{}", id.0))
}

pub fn label(name: &str) -> Option<&'static str> {
    COMMON.iter().find(|c| c.0 == name).map(|c| crate::i18n::tr(c.1))
}

#[derive(Clone, Debug, PartialEq)]
pub struct PermView {
    pub name: String,
    pub value: i32,
}

/// Permissions set on one channel.
pub fn channel(msg: &InMessage, names: &Names) -> Option<(u64, Vec<PermView>)> {
    let InMessage::ChannelPermList(list) = msg else { return None };
    let id = list.iter().next()?.channel_id.0;
    let perms = list
        .iter()
        .map(|p| PermView { name: name(names, p.permission_id), value: p.permission_value })
        .collect();
    Some((id, perms))
}

/// The server reports an empty list as an error.
pub fn is_empty(e: &CommandError) -> bool {
    matches!(e.error, TsError::DatabaseEmptyResult | TsError::PermissionEmptyResult)
}

pub fn refusal(e: &CommandError, names: &Names) -> String {
    let missing = e
        .missing_permission
        .filter(|p| p.0 != 0)
        .map(|p| format!(" ({})", name(names, p)))
        .unwrap_or_default();
    match e.error {
        TsError::PermissionsClientInsufficient
        | TsError::PermissionsInsufficientGroupPower
        | TsError::PermissionsInsufficientPermissionPower => {
            trf!("You do not have permission to do this{missing}", missing)
        }
        TsError::ChannelInvalidPassword => tr!("This channel needs a password. Join it once and the password will be remembered.").into(),
        TsError::FileAlreadyExists => tr!("A file with this name already exists").into(),
        TsError::ChannelNotEmpty => tr!("Someone is in the channel, so the server did not delete it").into(),
        e => trf!("The server refused: {error}{missing}", error = e, missing),
    }
}
