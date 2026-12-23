//! Password encryption with the Windows account key (DPAPI): only the same account
//! on the same computer can read them.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 }
}

/// Copies the result and frees the memory allocated by the system.
fn take(ok: i32, out: CRYPT_INTEGER_BLOB) -> Option<Vec<u8>> {
    if ok == 0 || out.pbData.is_null() {
        return None;
    }
    // SAFETY: on success the system returns a buffer of the given length, freed with LocalFree.
    unsafe {
        let data = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Some(data)
    }
}

pub fn seal(text: &str) -> Option<String> {
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: the input lives through the call and the system does not change it.
    let ok = unsafe {
        let input = blob(text.as_bytes());
        CryptProtectData(&input, null(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
    };
    Some(take(ok, out)?.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn open(sealed: &str) -> Option<String> {
    let data: Vec<u8> = sealed
        .as_bytes()
        .chunks(2)
        .map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok())
        .collect::<Option<_>>()?;
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: as above.
    let ok = unsafe {
        let input = blob(&data);
        CryptUnprotectData(&input, null_mut(), null(), null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
    };
    String::from_utf8(take(ok, out)?).ok()
}
