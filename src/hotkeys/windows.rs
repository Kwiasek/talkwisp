//! Key state and names on Windows.

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyNameTextW, MapVirtualKeyW, MAPVK_VK_TO_VSC_EX,
};

pub fn key_down(vk: u16) -> bool {
    // SAFETY: the function has no preconditions.
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

pub fn key_name(vk: u16) -> Option<String> {
    let mut buf = [0u16; 64];
    // SAFETY: the buffer has the given length and lives through the call.
    let len = unsafe {
        let scan = MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC_EX);
        let extended = (scan & 0xFF00 == 0xE000) as i32;
        GetKeyNameTextW(((scan & 0xFF) << 16) as i32 | extended << 24, buf.as_mut_ptr(), 64)
    };
    (len > 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
}
