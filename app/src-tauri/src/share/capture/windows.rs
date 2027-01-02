//! What the capture asks Windows.

use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ACCESS_DENIED, HANDLE, POINT,
};
use windows_sys::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
};
use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, GetUserObjectInformationW, OpenInputDesktop, DESKTOP_READOBJECTS, UOI_NAME,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyboardLayout, MapVirtualKeyExW, ToUnicodeEx, MAPVK_VSC_TO_VK_EX,
    VIRTUAL_KEY, VK_CONTROL, VK_LBUTTON, VK_LWIN, VK_MBUTTON, VK_MENU, VK_RBUTTON, VK_RWIN,
    VK_SHIFT, VK_XBUTTON1, VK_XBUTTON2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetSystemMetrics,
    GetWindowThreadProcessId, GUITHREADINFO, SM_CMONITORS, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

/// The scan code of the key right of P: `@` on the Japanese layout, `[` on the US one.
const RIGHT_OF_P: u32 = 0x1A;
/// A ToUnicodeEx flag which leaves the keyboard state (dead keys) of the program in front alone.
const KEEP_STATE: u32 = 4;

pub fn jis() -> bool {
    // SAFETY: plain queries; the buffers outlive the calls
    unsafe {
        let layout = GetKeyboardLayout(typed_thread());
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

/// The thread of the window which is typed into, whose layout is the one in effect. It is not always the one of the
/// window in front: in Notepad of Windows 11 the two differ, and only the first follows a change of the layout.
fn typed_thread() -> u32 {
    // SAFETY: plain queries; the structure outlives the call, and its size is the one given
    unsafe {
        let mut info: GUITHREADINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        // 0: the thread in front
        let window = if GetGUIThreadInfo(0, &mut info) != 0 && !info.hwndFocus.is_null() {
            info.hwndFocus
        } else {
            GetForegroundWindow()
        };
        GetWindowThreadProcessId(window, std::ptr::null_mut())
    }
}

/// The input now goes past the capture: UAC or the lock screen is up, or a window of a higher privilege is in
/// front. Windows gives a program's hooks nothing of those, so the capture would stay "over there" for good.
pub fn elsewhere() -> bool {
    secure_desktop() || higher_window()
}

fn secure_desktop() -> bool {
    // SAFETY: the desktop is closed again; the buffer outlives the call, and its size is the one given
    unsafe {
        // The user's programs cannot open the desktop of UAC and of the lock screen
        let desktop = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if desktop.is_null() {
            return true;
        }
        let mut name = [0u16; 64];
        let told = GetUserObjectInformationW(
            desktop,
            UOI_NAME,
            name.as_mut_ptr().cast(),
            std::mem::size_of_val(&name) as u32,
            std::ptr::null_mut(),
        );
        CloseDesktop(desktop);
        let usual: Vec<u16> = "Default\0".encode_utf16().collect();
        told != 0 && !name.starts_with(&usual)
    }
}

fn higher_window() -> bool {
    static MINE: OnceLock<Option<u32>> = OnceLock::new();
    // SAFETY: plain queries; the process handle is closed again
    unsafe {
        let Some(mine) = *MINE.get_or_init(|| integrity(GetCurrentProcess()).ok().flatten()) else {
            return false;
        };
        let mut id = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), &mut id);
        if id == 0 {
            return false;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let theirs = integrity(process);
        CloseHandle(process);
        match theirs {
            Ok(theirs) => theirs.is_some_and(|theirs| theirs > mine),
            // The token of a process of a higher privilege is refused
            Err(error) => error == ERROR_ACCESS_DENIED,
        }
    }
}

/// The integrity level of `process`, or the error which kept its token from being opened.
///
/// # Safety
///
/// `process` is a process handle with query rights.
unsafe fn integrity(process: HANDLE) -> Result<Option<u32>, u32> {
    let mut token: HANDLE = std::ptr::null_mut();
    if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
        return Err(GetLastError());
    }
    // u64s: the label in it is a structure with a pointer
    let mut label = [0u64; 16];
    let mut length = 0;
    let told = GetTokenInformation(
        token,
        TokenIntegrityLevel,
        label.as_mut_ptr().cast(),
        std::mem::size_of_val(&label) as u32,
        &mut length,
    );
    CloseHandle(token);
    if told == 0 {
        return Ok(None);
    }
    let sid = (*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
    let count = *GetSidSubAuthorityCount(sid);
    Ok(count
        .checked_sub(1)
        .map(|last| *GetSidSubAuthority(sid, u32::from(last))))
}

/// 半角/全角, カタカナひらがな and 英数 never come up on the Japanese layout: their press is all there is.
pub fn releases(key: u32, jis: bool) -> bool {
    !(jis && [41, 93, 58].contains(&key))
}

pub fn button_held() -> bool {
    any_down(&[VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2])
}

/// Shift, Ctrl, Alt or the Windows key is down. The hooks hold its release back while the input is taken, so this
/// PC would go on taking it as held. Not every key is asked for: those whose release never comes (`releases`) may
/// read as down for good.
pub fn modifier_held() -> bool {
    any_down(&[VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN])
}

fn any_down(keys: &[VIRTUAL_KEY]) -> bool {
    // SAFETY: a plain query
    keys.iter()
        .any(|key| unsafe { GetAsyncKeyState(i32::from(*key)) } < 0)
}

/// The number of screens and the area they make: the capture goes on with the edges as they were when it started.
pub fn screens() -> [i32; 5] {
    [
        SM_CMONITORS,
        SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
        SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN,
    ]
    // SAFETY: a plain query
    .map(|what| unsafe { GetSystemMetrics(what) })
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
