//! Interface languages. English texts in the code are the keys of `locales/*.json`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::OnceLock;

pub struct Language {
    pub code: &'static str,
    pub name: &'static str,
    json: &'static str,
    texts: OnceLock<HashMap<String, String>>,
}

const fn language(code: &'static str, name: &'static str, json: &'static str) -> Language {
    Language { code, name, json, texts: OnceLock::new() }
}

pub static LANGUAGES: [Language; 6] = [
    language("en", "English", "{}"),
    language("pl", "Polski", include_str!("../locales/pl.json")),
    language("de", "Deutsch", include_str!("../locales/de.json")),
    language("fr", "Français", include_str!("../locales/fr.json")),
    language("es", "Español", include_str!("../locales/es.json")),
    language("uk", "Українська", include_str!("../locales/uk.json")),
];

static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// The language for a tag such as `pl-PL`; English when there is no translation.
fn find(tag: &str) -> usize {
    let code = tag.split(['-', '_', '.']).next().unwrap_or_default().to_lowercase();
    LANGUAGES.iter().position(|l| l.code == code).unwrap_or(0)
}

/// Sets the language; an empty code follows the system.
pub fn set(code: &str) {
    let tag = if code.is_empty() { sys_locale::get_locale().unwrap_or_default() } else { code.into() };
    CURRENT.store(find(&tag), Relaxed);
}

fn lookup(l: &'static Language, key: &str) -> Option<&'static str> {
    let texts = l.texts.get_or_init(|| serde_json::from_str(l.json).unwrap_or_default());
    texts.get(key).map(String::as_str)
}

pub fn tr(key: &'static str) -> &'static str {
    lookup(&LANGUAGES[CURRENT.load(Relaxed)], key).unwrap_or(key)
}

/// Replaces `{name}` with values; braces inside the values are left alone.
pub fn fill(text: &str, values: &[(&str, String)]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find('}').map_or(rest.len(), |e| e + 1);
        let name = rest[1..end].trim_end_matches('}');
        match values.iter().find(|v| v.0 == name) {
            Some(v) => out.push_str(&v.1),
            None => out.push_str(&rest[..end]),
        }
        rest = &rest[end..];
    }
    out + rest
}

/// Translates a text.
macro_rules! tr {
    ($key:literal) => {
        $crate::i18n::tr($key)
    };
}

/// Marks a text that is translated where it is shown, for use in constants.
macro_rules! key {
    ($key:literal) => {
        $key
    };
}

/// Translates a text with `{name}` placeholders.
macro_rules! trf {
    (@value $name:ident) => { $name.to_string() };
    (@value $name:ident $value:expr) => { $value.to_string() };
    ($key:literal $(, $name:ident $(= $value:expr)?)* $(,)?) => {
        $crate::i18n::fill($crate::i18n::tr($key), &[$((stringify!($name), trf!(@value $name $($value)?))),*])
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    fn sources(dir: &Path, out: &mut String) {
        for f in std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()) {
            if f.is_dir() {
                sources(&f, out);
            } else if f.file_name().unwrap() != "i18n.rs" {
                let text = std::fs::read_to_string(&f).unwrap();
                out.push_str(text.split("#[cfg(test)]\nmod tests").next().unwrap());
            }
        }
    }

    fn used() -> BTreeSet<String> {
        let mut code = String::new();
        sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut code);
        let code = code.replace("\r\n", "\n");
        let mut keys = BTreeSet::new();
        for start in ["tr!(", "trf!(", "key!("] {
            for part in code.split(start).skip(1) {
                let Some(text) = part.trim_start().strip_prefix('"') else { continue };
                keys.insert(text.split('"').next().unwrap().to_string());
            }
        }
        keys
    }

    fn names(text: &str) -> BTreeSet<&str> {
        text.split('{').skip(1).filter_map(|p| p.split('}').next()).collect()
    }

    #[test]
    fn every_language_is_complete() {
        let used = used();
        assert!(used.len() > 200);
        for l in LANGUAGES.iter().skip(1) {
            let texts: HashMap<String, String> = serde_json::from_str(l.json).unwrap();
            let have: BTreeSet<_> = texts.keys().cloned().collect();
            let missing: Vec<_> = used.difference(&have).collect();
            let unused: Vec<_> = have.difference(&used).collect();
            assert!(missing.is_empty() && unused.is_empty(), "{}: missing {missing:?}, unused {unused:?}", l.code);
            for (key, text) in &texts {
                assert_eq!(names(key), names(text), "{}: {key}", l.code);
                assert!(!text.trim().is_empty(), "{}: {key}", l.code);
            }
        }
    }

    #[test]
    fn system_tags_and_placeholders() {
        assert_eq!(LANGUAGES[find("pl_PL.UTF-8")].code, "pl");
        assert_eq!(LANGUAGES[find("de-AT")].code, "de");
        assert_eq!(LANGUAGES[find("xx")].code, "en");
        assert_eq!(fill("{a}, {b} {c}", &[("a", "{b}".into()), ("b", "2".into())]), "{b}, 2 {c}");
    }
}
