//! Sample events for looking at the interface without a server.

use tsclientlib::ChannelType;

use crate::model::{Badge, ChannelCan, ChannelView, ClientView, Entry, Details, Group, Snapshot, Spacer};
use crate::notices::Room;
use crate::perms::PermView;
use crate::pictures::Pic;
use crate::transfers::{FileView, Stage, TransferView};
use crate::session::{ChatMessage, RoomId, State, Ui, Voice};

pub fn perms() -> Vec<PermView> {
    [("i_channel_needed_join_power", 50), ("i_channel_needed_modify_power", 75), ("i_icon_id", 5000)]
        .map(|(name, value)| PermView { name: name.into(), value })
        .into()
}

pub fn files() -> (Vec<FileView>, Vec<TransferView>) {
    let f = |name: &str, size, folder| FileView { name: name.into(), size, changed: "21.12.2026 18:40".into(), folder };
    let t = |id, name: &str, upload, done, stage| TransferView { id, name: name.into(), upload, done, total: 48_000_000, stage };
    (
        vec![f("Old recordings", 0, true), f("mix.mp3", 8_400_000, false), f("A very long file name that certainly does not fit in one line.zip", 912, false)],
        vec![
            t(1, "holiday.zip", true, 31_000_000, Stage::Running),
            t(2, "mix.mp3", false, 48_000_000, Stage::Done),
            t(3, "secret.txt", false, 0, Stage::Failed("You do not have permission to do this".into())),
        ],
    )
}

fn picture(pic: Pic, size: u32) -> Ui {
    Ui::Picture(pic, image::RgbaImage::from_fn(size, size, |x, y| {
        let on = (x * 6 / size + y * 6 / size) % 2 == 0;
        image::Rgba(if on { [200, 120, 60, 255] } else { [90, 200, 240, 255] })
    }))
}

pub fn events() -> Vec<Ui> {
    let ch = |id, depth, name: &str| ChannelView {
        entry: match id {
            3 => Entry::Password,
            4 => Entry::Full,
            5 => Entry::Denied,
            _ => Entry::Open,
        },
        id, depth, name: name.into(), topic: String::new(), locked: id == 3, spacer: None,
        icon: if id == 1 { 5000 } else { 0 }, kind: ChannelType::Permanent, codec: "Opus Voice", quality: 6,
        description: Some("[b]Rules[/b]\nBe kind. More: https://example.com/rules".into()),
        max_clients: (id == 2).then_some(12), talk_power: 0, can: ChannelCan::all(true),
    };
    let sp = |id, align, text: &str| ChannelView {
        spacer: Some(Spacer { align, text: text.into() }),
        ..ch(id, 0, "")
    };
    let group = |id, name: &str, icon| Group { id, name: name.into(), icon, to_add: 50, to_remove: 50 };
    let admin = group(6, "Server Admin", 300);
    let member = group(7, "Regular", 5000);
    let cl = |id, channel, name: &str| ClientView {
        badges: match id {
            1 => vec![Badge { icon: 300, title: "Server Admin".into() }],
            2 => vec![
                Badge { icon: 100, title: "Channel Admin".into() },
                Badge { icon: 5000, title: "Regular".into() },
            ],
            4 => vec![Badge { icon: 600, title: "Voice".into() }],
            _ => vec![],
        },
        avatar: if id == 2 { "a".into() } else { String::new() },
        server_groups: if id == 1 { vec![admin.clone()] } else { vec![member.clone()] },
        channel_group: Some(group(5, "Channel Admin", 100)),
        description: "I play in the evenings, write to me at www.example.org".into(),
        country: "PL".into(),
        uid: "abcDEFghiJKLmnoPQRstuVWXyz0=".into(),
        details: Some(Details {
            version: "3.6.2".into(), platform: "Windows".into(), first: "04.03.2021".into(),
            last: "23.12.2026".into(), connections: 482,
        }),
        id, channel, name: name.into(), mic_muted: id == 3, deaf: id == 4,
        away: (id == 5).then(String::new),
        ..Default::default()
    };
    let mut talk = ch(2, 0, "Chit-chat");
    talk.topic = "[b]Casual[/b] talk".into();
    let msg = |room, room_name: &str, from: &str, text: &str| {
        Ui::Chat(ChatMessage {
            room, room_name: room_name.into(), from: from.into(), own: from == "Tester", text: text.into(), poke: false, peer: String::new(),
        })
    };
    vec![
        Ui::Status(State::Online, "Night Shift".into()),
        Ui::Snapshot(Snapshot {
            server: "Night Shift".into(),
            icon: 5000,
            welcome: "Welcome to the server!".into(),
            max_clients: 32,
            version: "3.13.7".into(),
            server_groups: vec![admin.clone(), member.clone()],
            channel_groups: vec![group(5, "Channel Admin", 100), group(6, "Operator", 200), group(7, "Voice", 600), group(8, "Guest", 0)],
            own: 1,
            rights: crate::rights::Rights::all(),
            channels: vec![
                ch(1, 0, "Lobby"), sp(8, 'c', "Talk"), talk, ch(3, 1, "Quiet corner"),
                ch(4, 0, "A very long channel name that does not fit"), sp(9, '*', "-"), ch(5, 0, "AFK"),
            ],
            clients: vec![
                cl(1, 2, "Tester"), cl(2, 2, "Alex"), cl(3, 2, "Zoë"), cl(4, 2, "Bartholomew Longnickname"),
                cl(5, 5, "Iga"),
            ],
        }),
        picture(Pic::Icon(5000), 16),
        picture(Pic::Avatar("a".into()), 144),
        Ui::Voice(Voice { talking: vec![2], transmitting: true, whispering: vec![3], reply_to: Some(3) }),
        Ui::Notice(Room::Server, "Welcome to the server! Rules: [url]https://example.com/rules[/url]".into()),
        Ui::Notice(Room::Channel, "Alex joined the channel".into()),
        msg(RoomId::Channel, tr!("Channel"), "Alex", "Hey, look: https://example.com/film and www.example.org"),
        msg(RoomId::Channel, tr!("Channel"), "Tester", "[url=https://example.com/a]the guide[/url], thanks! This is a longer message that should wrap nicely onto the next line when the chat window runs out of space."),
        msg(RoomId::Private(3), "Zoë", "Zoë", "psst"),
    ]
}
