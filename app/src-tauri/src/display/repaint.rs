//! Makes the virtual monitor's screen "change" without changing what is seen (`settle`): a window of 2x2 pixels
//! that is all but clear (alpha 1 or 2 of 255) switches between the two, and Windows composes the screen again.
//! Touches and clicks go through it, and it takes no focus.

use super::settle::{BETWEEN, REPAINTS};
use windows_sys::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, DispatchMessageW, PeekMessageW, SetLayeredWindowAttributes,
    ShowWindow, LWA_ALPHA, MSG, PM_REMOVE, SW_SHOWNOACTIVATE, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

/// Paints at (`x`, `y`) of the desktop, on a thread of its own that ends with the window.
pub fn burst(x: i32, y: i32) {
    std::thread::spawn(move || paint(x, y, REPAINTS));
}

/// Paints there once (`settle::Flush`).
pub fn once(x: i32, y: i32) {
    std::thread::spawn(move || paint(x, y, 1));
}

fn paint(x: i32, y: i32, times: u32) {
    // SAFETY: affects only this thread; the position is in the monitor's pixels
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
    // SAFETY: a system class, a terminated name, and no parent, menu or data
    let window = unsafe {
        CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            x,
            y,
            2,
            2,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if window.is_null() {
        super::log::line("the screen could not be painted again (no window)");
        return;
    }
    // SAFETY: the window is this thread's and lives until the end of this function
    unsafe {
        SetLayeredWindowAttributes(window, 0, 1, LWA_ALPHA);
        ShowWindow(window, SW_SHOWNOACTIVATE);
    }
    for i in 0..times {
        // SAFETY: as above
        unsafe { SetLayeredWindowAttributes(window, 0, 1 + (i % 2) as u8, LWA_ALPHA) };
        pump();
        std::thread::sleep(BETWEEN);
    }
    // SAFETY: as above
    unsafe { DestroyWindow(window) };
    pump();
}

/// A thread with a window answers its messages: a change of the displays waits for every window to.
fn pump() {
    // SAFETY: a zeroed MSG is what PeekMessageW fills
    let mut message: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: `message` is valid for the calls
    unsafe {
        while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&message);
        }
    }
}
