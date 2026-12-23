//! Turns BBCode into plain text with clickable addresses.

use std::ops::Range;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rich {
    pub text: String,
    pub links: Vec<(Range<usize>, String)>,
}

const TAGS: [&str; 14] = [
    "b", "i", "u", "s", "url", "img", "color", "size", "center", "left", "right", "list", "*", "hr",
];

/// Only web pages are opened; other schemes could launch programs.
fn safe_url(s: &str) -> Option<String> {
    let s = s.trim();
    let lower = s.to_ascii_lowercase();
    let url = if lower.starts_with("http://") || lower.starts_with("https://") {
        s.to_string()
    } else if lower.starts_with("www.") {
        format!("https://{s}")
    } else {
        return None;
    };
    let ok = url.split_once("://").is_some_and(|(_, rest)| rest.len() > 2)
        && !url.chars().any(|c| c.is_whitespace() || c.is_control() || "\"<>\\^`{|}".contains(c));
    ok.then_some(url)
}

fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |x| x.1);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    authority.rsplit('@').next().unwrap_or(authority)
}

/// The tag at the start of `s`: (name, value, whether closing, length).
fn tag(s: &str) -> Option<(String, &str, bool, usize)> {
    let end = s.strip_prefix('[')?.find(']')? + 1;
    let inner = &s[1..end];
    let (closing, inner) = inner.strip_prefix('/').map_or((false, inner), |i| (true, i));
    let (name, value) = inner.split_once('=').unwrap_or((inner, ""));
    let name = name.to_ascii_lowercase();
    TAGS.contains(&name.as_str()).then_some((name, value, closing, end + 1))
}

pub fn parse(input: &str) -> Rich {
    let mut out = Rich::default();
    let mut open: Option<(usize, String)> = None;
    let mut plain_from = 0;
    let mut rest = input;
    while let Some(c) = rest.chars().next() {
        if let Some((name, value, closing, len)) = tag(rest) {
            rest = &rest[len..];
            if name == "url" {
                autolink(&mut out, plain_from);
                if !closing {
                    open = Some((out.text.len(), value.to_string()));
                } else if let Some((start, value)) = open.take() {
                    close_link(&mut out, start, &value);
                }
                plain_from = out.text.len();
            }
            continue;
        }
        out.text.push(c);
        rest = &rest[c.len_utf8()..];
    }
    autolink(&mut out, plain_from);
    out
}

fn close_link(out: &mut Rich, start: usize, value: &str) {
    // `autolink` may already have linked the label; the tag decides the target.
    out.links.retain(|(r, _)| r.start < start);
    let label = out.text[start..].to_string();
    let Some(url) = safe_url(if value.is_empty() { &label } else { value }) else { return };
    if label.trim().is_empty() {
        out.text.truncate(start);
        out.text.push_str(&url);
    } else if safe_url(&label).as_deref() != Some(&url) {
        // A label must not hide where the link really leads.
        out.text.push_str(&format!(" ({})", host(&url)));
    }
    out.links.push((start..out.text.len(), url));
}

fn autolink(out: &mut Rich, from: usize) {
    let mut pos = from;
    let text = out.text[from..].to_string();
    for word in text.split_inclusive(char::is_whitespace) {
        let lower = word.to_ascii_lowercase();
        let start = ["http://", "https://", "www."].iter().filter_map(|p| lower.find(p)).min();
        if let Some(s) = start {
            let mut url = word[s..].trim_end();
            loop {
                let cut = url.trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '"', '>', ']']);
                // A closing bracket stays if it belongs to the address.
                let cut = if cut.ends_with(')') && cut.matches(')').count() > cut.matches('(').count() {
                    &cut[..cut.len() - 1]
                } else {
                    cut
                };
                if cut.len() == url.len() {
                    break;
                }
                url = cut;
            }
            if let Some(target) = safe_url(url) {
                out.links.push((pos + s..pos + s + url.len(), target));
            }
        }
        pos += word.len();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links(s: &str) -> (String, Vec<(String, String)>) {
        let r = parse(s);
        let l = r.links.iter().map(|(x, u)| (r.text[x.clone()].to_string(), u.clone())).collect();
        (r.text, l)
    }
    fn pair(a: &str, b: &str) -> Vec<(String, String)> {
        vec![(a.into(), b.into())]
    }

    #[test]
    fn plain_and_tagged_links() {
        assert_eq!(links("zobacz https://a.pl/x, ok").1, pair("https://a.pl/x", "https://a.pl/x"));
        assert_eq!(links("(www.a.pl)").1, pair("www.a.pl", "https://www.a.pl"));
        let wiki = "https://pl.wikipedia.org/wiki/Rust_(język)";
        assert_eq!(links(wiki).1, pair(wiki, wiki));
        let (text, l) = links("[URL]https://a.pl[/URL] żółć");
        assert_eq!((text.as_str(), l), ("https://a.pl żółć", pair("https://a.pl", "https://a.pl")));
        assert_eq!(links("a https://a.pl b https://b.pl").1.len(), 2);
    }

    #[test]
    fn label_cannot_hide_target() {
        let (text, l) = links("[url=https://zly.example/x]https://bank.pl[/url]");
        assert_eq!(text, "https://bank.pl (zly.example)");
        assert_eq!(l, pair("https://bank.pl (zly.example)", "https://zly.example/x"));
        assert_eq!(links("[url=https://bank.pl@zly.example]x[/url]").0, "x (zly.example)");
    }

    #[test]
    fn unsafe_schemes_are_not_links() {
        for s in ["file:///c:/x.exe", "[url=javascript:alert(1)]x[/url]", "[url=ms-settings:a]x[/url]", "https://"] {
            assert!(links(s).1.is_empty(), "{s}");
        }
    }

    #[test]
    fn formatting_is_stripped_but_brackets_stay() {
        assert_eq!(parse("[b]Cześć[/b] [color=red]x[/color] [AFK] [").text, "Cześć x [AFK] [");
    }
}
