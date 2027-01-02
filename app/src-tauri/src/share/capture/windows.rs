//! What the capture asks Windows.

use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayout, MapVirtualKeyExW, ToUnicodeEx, MAPVK_VSC_TO_VK_EX,
    VK_LBUTTON, VK_LSHIFT, VK_LWIN, VK_MBUTTON, VK_RBUTTON, VK_RSHIFT, VK_RWIN,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowThreadProcessId,
    SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// The scan code of the key right of P: `@` on the Japanese layout, `[` on the US one.
const RIGHT_OF_P: u32 = 0x1A;
/// A ToUnicodeEx flag which leaves the keyboard state (dead keys) of the program in front alone.
const KEEP_STATE: u32 = 4;

pub fn jis() -> bool {
    // SAFETY: plain queries; the buffers outlive the calls
    unsafe {
        // The layout belongs to the thread which has the focus
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), std::ptr::null_mut());
        let layout = GetKeyboardLayout(thread);
        let key = MapVirtualKeyExW(RIGHT_OF_P, MAPVK_VSC_TO_VK_EX, layout);
        let state = [0u8; 256];
        let mut text = [0u16; 8];
        let length = ToUnicodeEx(
            key,
            RIGHT_OF_P,
            state.as_ptr(),
            text.as_mut_ptr(),
            text.len() as i32,
            KEEP_STATE,
            layout,
        );
        length == 1 && text[0] == u16::from(b'@')
    }
}

/// 半角/全角, カタカナひらがな and 英数 never come up on the Japanese layout: their press is all there is.
pub fn releases(key: u32, jis: bool) -> bool {
    !(jis && [41, 93, 58].contains(&key))
}

pub fn button_held() -> bool {
    // SAFETY: a plain query
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
        .iter()
        .any(|key| unsafe { GetAsyncKeyState(i32::from(*key)) } < 0)
}

/// The Shift and Meta keys which are down, as Linux's key codes.
pub fn modifiers_down() -> Vec<u32> {
    [
        (VK_LSHIFT, 42),
        (VK_RSHIFT, 54),
        (VK_LWIN, 125),
        (VK_RWIN, 126),
    ]
    .into_iter()
    // SAFETY: a plain query
    .filter(|(key, _)| unsafe { GetAsyncKeyState(i32::from(*key)) } < 0)
    .map(|(_, code)| code)
    .collect()
}

/// The hooks only hold the events back: the keyboard never left the window which has it.
pub fn keyboard_back() -> Result<(), String> {
    Ok(())
}

/// A capture starts only by a motion across the edge here: a pointer resting there starts none.
pub fn when_clear(
    _sides: Vec<&'static str>,
    clear: impl FnOnce(Result<(), String>) + Send + 'static,
) {
    clear(Ok(()));
}

/// How far along the edge (0 to 1 over all screens) the pointer left.
pub fn ratio(side: &str) -> Option<f64> {
    let mut at = POINT { x: 0, y: 0 };
    // SAFETY: plain queries; the point outlives the call
    unsafe {
        if GetCursorPos(&mut at) == 0 {
            return None;
        }
        let (place, start, length) = match side {
            "left" | "right" => (at.y, SM_YVIRTUALSCREEN, SM_CYVIRTUALSCREEN),
            _ => (at.x, SM_XVIRTUALSCREEN, SM_CXVIRTUALSCREEN),
        };
        let length = GetSystemMetrics(length);
        (length > 0).then(|| {
            (f64::from(place - GetSystemMetrics(start)) / f64::from(length)).clamp(0.0, 1.0)
        })
    }
}
