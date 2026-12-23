//! Finding people, channels and messages by a part of their text.

use std::collections::HashSet;

use crate::model::Snapshot;

/// Lowercase without accents, so that "zolw" finds "Żółw".
pub fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à'..='å' | 'ą' | 'ă' | 'ā' => 'a',
            'ç' | 'ć' | 'č' => 'c',
            'ď' | 'đ' => 'd',
            'è'..='ë' | 'ę' | 'ě' | 'ē' => 'e',
            'ì'..='ï' | 'ī' => 'i',
            'ł' => 'l',
            'ñ' | 'ń' | 'ň' => 'n',
            'ò'..='ö' | 'ø' | 'ő' => 'o',
            'ř' => 'r',
            'ś' | 'š' | 'ş' | 'ș' => 's',
            'ť' | 'ţ' | 'ț' => 't',
            'ù'..='ü' | 'ů' | 'ű' | 'ū' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            _ => c,
        })
        .collect()
}

/// What the channel list shows while searching.
#[derive(Debug, Default, PartialEq)]
pub struct Found {
    pub channels: HashSet<u64>,
    pub people: HashSet<u16>,
}

/// A found channel is shown with everybody in it, a found person with their channel,
/// and both with the channels they are inside. `None` when nothing is searched for.
pub fn tree(snap: &Snapshot, query: &str) -> Option<Found> {
    let query = fold(query.trim());
    if query.is_empty() {
        return None;
    }
    let mut found = Found::default();
    // The channels leading to the current one, by depth.
    let mut path: Vec<u64> = Vec::new();
    for ch in &snap.channels {
        path.truncate(ch.depth);
        path.push(ch.id);
        let whole = ch.spacer.is_none() && fold(&ch.name).contains(&query);
        let before = found.people.len();
        let people = snap.clients.iter().filter(|c| c.channel == ch.id);
        found.people.extend(people.filter(|c| whole || fold(&c.name).contains(&query)).map(|c| c.id));
        if whole || found.people.len() > before {
            found.channels.extend(&path);
        }
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap() -> Snapshot {
        crate::model::sample(
            &[(1, 0, "Lobby"), (2, 0, "Gry"), (3, 1, "Żółwie"), (4, 2, "Finał"), (5, 0, "AFK")],
            &[(1, 1, "Łukasz"), (2, 3, "Ola"), (3, 4, "Lukas"), (4, 5, "Ewa")],
        )
    }

    #[test]
    fn accents_and_case_do_not_matter() {
        assert_eq!(fold("ZAŻÓŁĆ Gęślą Jaźń"), "zazolc gesla jazn");
        assert_eq!(fold("Привіт"), "привіт");
    }

    #[test]
    fn people_are_shown_with_the_channels_around_them() {
        assert_eq!(tree(&snap(), "  "), None);
        let f = tree(&snap(), "lukas").unwrap();
        assert_eq!(f.people, HashSet::from([1, 3]));
        assert_eq!(f.channels, HashSet::from([1, 2, 3, 4]));
    }

    #[test]
    fn a_found_channel_shows_everybody_in_it() {
        let f = tree(&snap(), "zolw").unwrap();
        assert_eq!((f.people, f.channels), (HashSet::from([2]), HashSet::from([2, 3])));
        assert_eq!(tree(&snap(), "nobody"), Some(Found::default()));
    }
}
