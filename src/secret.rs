//! Encryption of saved passwords with a key held by the operating system.

#[cfg(windows)]
#[path = "secret/windows.rs"]
mod imp;
#[cfg(not(windows))]
#[path = "secret/linux.rs"]
mod imp;

pub use imp::{open, seal};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_round_trip_and_damage() {
        let sealed = seal("zażółć 123").unwrap();
        // Short pieces can appear in the encrypted text by chance.
        let hex: String = "zażółć 123".bytes().map(|b| format!("{b:02x}")).collect();
        assert!(!sealed.contains("zażółć") && !sealed.to_lowercase().contains(&hex) && sealed.len() > 50);
        assert_eq!(open(&sealed).as_deref(), Some("zażółć 123"));
        assert_eq!(open("damaged"), None);
        assert_eq!(open(&sealed[..sealed.len() - 8]), None);
        assert_eq!(open(""), None);
    }
}
