//! Starting together with the system. The system's own list is the only record of it.

/// Passed when the system starts the program: the window opens minimized.
pub const BACKGROUND: &str = "--background";

#[cfg(windows)]
mod imp {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::*;

    const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    /// Programs switched off in Task Manager stay in `RUN` and are marked here.
    const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn check(code: u32) -> std::io::Result<()> {
        if code == ERROR_SUCCESS { Ok(()) } else { Err(std::io::Error::from_raw_os_error(code as i32)) }
    }

    fn delete(key: &str, name: &str) -> std::io::Result<()> {
        // SAFETY: both texts end with a zero and live through the call.
        match unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr()) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            code => check(code),
        }
    }

    pub fn is_on(name: &str) -> bool {
        let mut mark = [0u8; 64];
        let mut size = mark.len() as u32;
        // SAFETY: the texts end with a zero; `size` is the length of the buffer.
        unsafe {
            let get = |key: &str, kind, data: *mut u8, size: *mut u32| {
                RegGetValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr(), kind, std::ptr::null_mut(), data.cast(), size)
            };
            if get(RUN, RRF_RT_REG_SZ, std::ptr::null_mut(), std::ptr::null_mut()) != ERROR_SUCCESS {
                return false;
            }
            // An odd first byte means switched off.
            get(APPROVED, RRF_RT_REG_BINARY, mark.as_mut_ptr(), &mut size) != ERROR_SUCCESS || mark[0] % 2 == 0
        }
    }

    pub fn set(name: &str, on: bool) -> std::io::Result<()> {
        delete(APPROVED, name)?;
        if !on {
            return delete(RUN, name);
        }
        let command = wide(&format!("\"{}\" {}", std::env::current_exe()?.display(), super::BACKGROUND));
        // SAFETY: the texts end with a zero; the size is given in bytes.
        check(unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                wide(RUN).as_ptr(),
                wide(name).as_ptr(),
                REG_SZ,
                command.as_ptr().cast(),
                (command.len() * 2) as u32,
            )
        })
    }
}

#[cfg(not(windows))]
mod imp {
    use std::path::PathBuf;

    fn file(name: &str) -> std::io::Result<PathBuf> {
        let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute());
        let config = config.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")));
        let config = config.ok_or_else(|| std::io::Error::other("HOME is not set"))?;
        Ok(config.join("autostart").join(format!("{}.desktop", name.to_lowercase())))
    }

    pub fn is_on(name: &str) -> bool {
        // Desktops switch an entry off by adding `Hidden=true` or their own key.
        file(name).and_then(std::fs::read_to_string).is_ok_and(|s| {
            !s.lines().any(|l| matches!(l.trim(), "Hidden=true" | "X-GNOME-Autostart-enabled=false"))
        })
    }

    pub fn set(name: &str, on: bool) -> std::io::Result<()> {
        let file = file(name)?;
        if !on {
            return match std::fs::remove_file(file) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let exe = std::env::current_exe()?.display().to_string();
        // Inside quotes these need a backslash, which the file format itself doubles; % starts a code.
        let mut quoted = String::new();
        for c in exe.chars() {
            match c {
                '"' | '`' | '$' => quoted.extend(['\\', '\\', c]),
                '\\' => quoted.push_str(r"\\\\"),
                '%' => quoted.push_str("%%"),
                c => quoted.push(c),
            }
        }
        std::fs::create_dir_all(file.parent().expect("the file is in a folder"))?;
        std::fs::write(
            file,
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec=\"{quoted}\" {}\nIcon=talkwisp\nTerminal=false\n", super::BACKGROUND),
        )
    }
}

const NAME: &str = "Talkwisp";

pub fn is_on() -> bool {
    imp::is_on(NAME)
}

pub fn set(on: bool) -> std::io::Result<()> {
    imp::set(NAME, on)
}

#[cfg(test)]
mod tests {
    use super::imp;

    #[test]
    fn can_be_switched_on_and_off() {
        // Not the real name, so the user's own setting stays.
        let name = format!("TalkwispTest{}", std::process::id());
        assert!(!imp::is_on(&name));
        imp::set(&name, true).unwrap();
        assert!(imp::is_on(&name));
        imp::set(&name, true).unwrap();
        imp::set(&name, false).unwrap();
        assert!(!imp::is_on(&name));
        imp::set(&name, false).unwrap();
    }
}
