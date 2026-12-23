//! The taskbar button's icon on Windows.
//!
//! The taskbar ignores the window's own icon and shows the one from the program file, unless
//! the window names another icon file. It redraws the button a few seconds after a change.

use std::path::Path;

use windows::core::{Result, HSTRING};
use windows::Win32::Foundation::{HWND, PROPERTYKEY};
use windows::Win32::Storage::EnhancedStorage::{
    PKEY_AppUserModel_ID, PKEY_AppUserModel_RelaunchCommand, PKEY_AppUserModel_RelaunchDisplayNameResource,
    PKEY_AppUserModel_RelaunchIconResource,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};

/// The installer gives its shortcut the same identifier, so both share one button.
const APP_ID: &str = "Kwiasek.Talkwisp";

/// A pinned button keeps using the icon file it was pinned with, so a few are kept.
const KEPT: usize = 24;

fn set(store: &IPropertyStore, key: &PROPERTYKEY, value: &str) -> Result<()> {
    // SAFETY: the key and value live through the call, and the store copies them.
    unsafe { store.SetValue(key, &PROPVARIANT::from(HSTRING::from(value).to_string().as_str())) }
}

fn save(dir: &Path, name: &str, ico: &[u8]) -> std::io::Result<std::path::PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join(name);
    if !path.exists() {
        std::fs::write(&path, ico)?;
    }
    let mut old: Vec<_> = std::fs::read_dir(dir)?
        .flatten()
        .filter(|f| f.path() != path && f.path().extension().is_some_and(|e| e == "ico"))
        .filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path())))
        .collect();
    old.sort();
    old.reverse();
    for (_, path) in old.into_iter().skip(KEPT) {
        let _ = std::fs::remove_file(path);
    }
    Ok(path)
}

pub fn set_icon(hwnd: isize, dir: &Path, name: &str, ico: &[u8]) -> anyhow::Result<()> {
    let icon = save(dir, name, ico)?;
    let exe = std::env::current_exe()?;
    // SAFETY: the handle belongs to our open window, and the store is released on return.
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(HWND(hwnd as _))? };
    set(&store, &PKEY_AppUserModel_RelaunchCommand, &format!("\"{}\"", exe.display()))?;
    set(&store, &PKEY_AppUserModel_RelaunchDisplayNameResource, "Talkwisp")?;
    set(&store, &PKEY_AppUserModel_RelaunchIconResource, &format!("{},0", icon.display()))?;
    set(&store, &PKEY_AppUserModel_ID, APP_ID)?;
    Ok(())
}
