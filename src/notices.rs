//! Server notices: who joined, left, was moved or kicked.

use crate::sounds::Sound;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    Server,
    Channel,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cause {
    Normal,
    Timeout,
    Moved,
    Kick,
    Ban,
}

#[derive(Debug)]
pub enum Change {
    Connected { name: String, channel: u64 },
    Gone { name: String, channel: u64, cause: Cause, by: Option<String> },
    Switched { own: bool, name: String, from: u64, to: u64, to_name: String, cause: Cause, by: Option<String> },
    Renamed { old: String, new: String, channel: u64 },
}

#[derive(Debug, Default, PartialEq)]
pub struct Notice {
    pub lines: Vec<(Room, String)>,
    pub sound: Option<Sound>,
}

/// `here` is the channel we are in after the change.
pub fn describe(change: Change, here: u64) -> Notice {
    let by = |b: Option<String>| b.map(|b| trf!(" by {who}", who = b)).unwrap_or_default();
    let mut n = Notice::default();
    match change {
        Change::Connected { name, channel } => {
            n.lines.push((Room::Server, trf!("{name} connected to the server", name)));
            if channel == here {
                n.lines.push((Room::Channel, trf!("{name} joined the channel", name)));
                n.sound = Some(Sound::Joined);
            }
        }
        Change::Gone { name, channel, cause, by: b } => {
            let text = match cause {
                Cause::Timeout => trf!("{name} lost the connection", name),
                Cause::Kick => trf!("{name} was kicked from the server{by}", name, by = by(b)),
                Cause::Ban => trf!("{name} was banned{by}", name, by = by(b)),
                _ => trf!("{name} disconnected", name),
            };
            if channel == here {
                n.lines.push((Room::Channel, text.clone()));
                n.sound = Some(Sound::Left);
            }
            n.lines.push((Room::Server, text));
        }
        Change::Switched { own: true, to_name, cause, by: b, .. } => {
            n.sound = Some(if cause == Cause::Normal { Sound::Joined } else { Sound::Moved });
            let text = match cause {
                Cause::Moved => trf!("You were moved to {channel}{by}", channel = to_name, by = by(b)),
                Cause::Kick => trf!("You were kicked from the channel{by} and are now in {channel}", channel = to_name, by = by(b)),
                _ => trf!("You are in {channel}", channel = to_name),
            };
            n.lines.push((Room::Channel, text));
        }
        Change::Switched { name, from, to, to_name, cause, by: b, .. } => {
            let text = if to == here {
                match cause {
                    Cause::Moved => trf!("{name} was moved to this channel{by}", name, by = by(b)),
                    _ => trf!("{name} joined the channel", name),
                }
            } else if from == here {
                match cause {
                    Cause::Moved => trf!("{name} was moved to {channel}{by}", name, channel = to_name, by = by(b)),
                    Cause::Kick => trf!("{name} was kicked from the channel{by}", name, by = by(b)),
                    _ => trf!("{name} went to {channel}", name, channel = to_name),
                }
            } else {
                return n;
            };
            n.sound = Some(match cause {
                Cause::Moved => Sound::Moved,
                _ if to == here => Sound::Joined,
                _ => Sound::Left,
            });
            n.lines.push((Room::Channel, text));
        }
        Change::Renamed { old, new, channel } => {
            let text = trf!("{old} is now called {new}", old, new);
            if channel == here {
                n.lines.push((Room::Channel, text.clone()));
            }
            n.lines.push((Room::Server, text));
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn switched(own: bool, from: u64, to: u64, cause: Cause) -> Notice {
        let c = Change::Switched {
            own, name: "Olek".into(), from, to, to_name: "Lobby".into(), cause, by: Some("Admin".into()),
        };
        describe(c, if own { to } else { 1 })
    }

    #[test]
    fn sounds_only_concern_our_channel() {
        assert_eq!(switched(false, 2, 1, Cause::Normal).sound, Some(Sound::Joined));
        assert_eq!(switched(false, 1, 2, Cause::Normal).sound, Some(Sound::Left));
        assert_eq!(switched(false, 1, 2, Cause::Moved).sound, Some(Sound::Moved));
        assert_eq!(switched(false, 2, 3, Cause::Normal), Notice::default());
        let far = describe(Change::Connected { name: "A".into(), channel: 9 }, 1);
        assert_eq!((far.sound, far.lines.len()), (None, 1));
    }

    #[test]
    fn being_moved_names_the_person() {
        let n = switched(true, 1, 2, Cause::Moved);
        assert_eq!(n.sound, Some(Sound::Moved));
        assert_eq!(n.lines[0].1, "You were moved to Lobby by Admin");
    }
}
