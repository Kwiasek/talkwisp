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
        assert!(!sealed.contains("123") && sealed.len() > 50);
        assert_eq!(open(&sealed).as_deref(), Some("zażółć 123"));
        assert_eq!(open("damaged"), None);
        assert_eq!(open(&sealed[..sealed.len() - 8]), None);
        assert_eq!(open(""), None);
    }
}
