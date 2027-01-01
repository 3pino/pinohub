//! The test screen of the measurement. The patches are of random cells, so that their picture is large enough to be
//! told from the pointer's.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::mpsc::{self, TryRecvError};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreatePen, CreateSolidBrush, DeleteObject, DrawTextW, EndPaint,
    FillRect, GdiFlush, GetDC, InvalidateRect, LineTo, MoveToEx, ReleaseDC, SelectObject,
    SetBkMode, SetDIBitsToDevice, SetTextColor, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DEFAULT_CHARSET, DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, FW_NORMAL, HBRUSH, HDC, HFONT, HPEN,
    PAINTSTRUCT, PS_SOLID, TRANSPARENT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{
    CreateWaitableTimerExW, SetWaitableTimer, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
    TIMER_ALL_ACCESS,
};
use windows_sys::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT,
};
use windows_sys::Win32::UI::Input::Pointer::{GetPointerInfo, POINTER_INFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos, LoadCursorW,
    MsgWaitForMultipleObjects, PeekMessageW, RegisterClassExW, SetCursorPos, ShowWindow, IDC_ARROW,
    MSG, PA_NOACTIVATE, PM_REMOVE, QS_ALLINPUT, SW_SHOWNOACTIVATE, WM_ERASEBKGND, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_POINTERACTIVATE, WM_POINTERDOWN, WM_POINTERUP,
    WM_POINTERUPDATE, WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

/// Also the side of the moving patch.
const TAP_PATCH: i32 = 320;
const MOVING_PATCH: i32 = 640;
const CELL: i32 = 8;
/// The moving patch is painted this often.
const STEP: Duration = Duration::from_micros(16_667);

pub enum Command {
    /// The two lines at the top.
    Text(String, String),
    Animate(bool),
    /// Lines follow the fingers.
    Draw(bool),
    /// Desktop pixels; None: back to where it was.
    Pointer(Option<(i32, i32)>),
    Close,
}

pub enum Event {
    /// `down`: a finger came down.
    Touched { at: u64, down: bool },
    Painted { at: u64 },
    Moved { at: u64 },
}

pub struct Canvas {
    commands: mpsc::Sender<Command>,
    pub events: UnboundedReceiver<Event>,
}

impl Canvas {
    /// `rect`: left, top, width, height on the desktop. Times are microseconds after `epoch`.
    pub fn open(rect: (i32, i32, i32, i32), epoch: Instant) -> Result<Self, String> {
        let (commands, incoming) = mpsc::channel();
        let (said, events) = unbounded_channel();
        let (ready, started) = mpsc::channel();
        std::thread::Builder::new()
            .name("pinohub-measure".into())
            .spawn(move || serve(rect, epoch, incoming, said, ready))
            .map_err(|e| e.to_string())?;
        match started.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Self { commands, events }),
            Ok(Err(why)) => Err(why),
            Err(_) => Err("the test screen does not answer".to_string()),
        }
    }

    pub fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        self.send(Command::Close);
    }
}

struct State {
    events: UnboundedSender<Event>,
    epoch: Instant,
    origin: (i32, i32),
    size: (i32, i32),
    title: Vec<u16>,
    line: Vec<u16>,
    drawing: bool,
    /// Where each finger that is down was.
    last: HashMap<u32, (i32, i32)>,
    random: u32,
    moved: i32,
    font: HFONT,
    pen: HPEN,
    background: HBRUSH,
    saved_pointer: Option<POINT>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// A step of the mouse of no account: Windows hides the pointer after touches, until the mouse moves again.
fn show_pointer() {
    for dx in [1, -1] {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_MOVE,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        // SAFETY: one INPUT of the size given
        unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16)
}

impl State {
    fn now(&self) -> u64 {
        self.epoch.elapsed().as_micros() as u64
    }

    fn header_height(&self) -> i32 {
        (self.size.1 / 6).max(120)
    }

    fn patch(&mut self, dc: HDC, x: i32, y: i32, side: i32) {
        let cells = side / CELL;
        let mut pixels = vec![0u32; (side * side) as usize];
        for cell_y in 0..cells {
            for cell_x in 0..cells {
                // xorshift
                self.random ^= self.random << 13;
                self.random ^= self.random >> 17;
                self.random ^= self.random << 5;
                let color = self.random & 0x00ff_ffff;
                for row in 0..CELL {
                    let start = ((cell_y * CELL + row) * side + cell_x * CELL) as usize;
                    pixels[start..start + CELL as usize].fill(color);
                }
            }
        }
        let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
        info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
        info.bmiHeader.biWidth = side;
        // Top-down
        info.bmiHeader.biHeight = -side;
        info.bmiHeader.biPlanes = 1;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = BI_RGB;
        // SAFETY: the pixels are `side` x `side` of 32 bits, as the header says
        unsafe {
            SetDIBitsToDevice(
                dc,
                x,
                y,
                side as u32,
                side as u32,
                0,
                0,
                0,
                side as u32,
                pixels.as_ptr().cast(),
                &info,
                DIB_RGB_COLORS,
            );
        }
    }

    fn tap_patch(&mut self, window: HWND) {
        let side = TAP_PATCH.min(self.size.0).min(self.size.1) / CELL * CELL;
        let (x, y) = ((self.size.0 - side) / 2, (self.size.1 - side) / 2);
        // SAFETY: the window is this thread's; the DC is released below
        let dc = unsafe { GetDC(window) };
        self.patch(dc, x, y, side);
        // SAFETY: as above
        unsafe {
            ReleaseDC(window, dc);
            GdiFlush();
        }
    }

    fn moving_patch(&mut self, window: HWND) {
        let side = MOVING_PATCH
            .min(self.size.0)
            .min(self.size.1 - self.header_height())
            / CELL
            * CELL;
        if side <= 0 {
            return;
        }
        self.moved = (self.moved + 24) % (self.size.0 - side).max(1);
        let y = self.header_height();
        // SAFETY: the window is this thread's; the DC is released below
        let dc = unsafe { GetDC(window) };
        self.patch(dc, self.moved, y, side);
        // SAFETY: as above
        unsafe {
            ReleaseDC(window, dc);
            GdiFlush();
        }
    }

    fn line_to(&mut self, window: HWND, from: (i32, i32), to: (i32, i32)) {
        // SAFETY: the window is this thread's; the DC is released below; the pen lives as long as the window
        unsafe {
            let dc = GetDC(window);
            let before = SelectObject(dc, self.pen);
            MoveToEx(dc, from.0, from.1, std::ptr::null_mut());
            LineTo(dc, to.0, to.1);
            SelectObject(dc, before);
            ReleaseDC(window, dc);
            GdiFlush();
        }
    }

    fn pointer(&mut self, window: HWND, message: u32, id: u32) {
        // SAFETY: a zeroed POINTER_INFO is what the call fills
        let mut info: POINTER_INFO = unsafe { std::mem::zeroed() };
        // SAFETY: `info` is valid for the call
        if unsafe { GetPointerInfo(id, &mut info) } == 0 {
            return;
        }
        let at = (
            info.ptPixelLocation.x - self.origin.0,
            info.ptPixelLocation.y - self.origin.1,
        );
        self.touched(
            window,
            id,
            at,
            message == WM_POINTERDOWN,
            message == WM_POINTERUP,
        );
    }

    /// Also the mouse, where Windows does not take touches.
    fn touched(&mut self, window: HWND, id: u32, at: (i32, i32), down: bool, up: bool) {
        let _ = self.events.send(Event::Touched {
            at: self.now(),
            down,
        });
        if self.drawing {
            let from = if down {
                at
            } else {
                self.last.get(&id).copied().unwrap_or(at)
            };
            self.line_to(window, from, (at.0 + i32::from(down), at.1));
            if up {
                self.last.remove(&id);
            } else {
                self.last.insert(id, at);
            }
            let _ = self.events.send(Event::Painted { at: self.now() });
        } else if down {
            self.tap_patch(window);
            let _ = self.events.send(Event::Painted { at: self.now() });
        }
    }

    fn paint(&mut self, window: HWND) {
        // SAFETY: a zeroed PAINTSTRUCT is what BeginPaint fills; EndPaint follows
        unsafe {
            let mut paint: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(window, &mut paint);
            FillRect(dc, &paint.rcPaint, self.background);
            let before = SelectObject(dc, self.font);
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, rgb(255, 255, 255));
            let height = self.header_height();
            for (text, top) in [(&self.title, height / 6), (&self.line, height / 2)] {
                let mut area = RECT {
                    left: 0,
                    top,
                    right: self.size.0,
                    bottom: top + height / 3,
                };
                DrawTextW(dc, text.as_ptr(), -1, &mut area, DT_CENTER | DT_SINGLELINE);
            }
            SelectObject(dc, before);
            EndPaint(window, &paint);
        }
    }
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_POINTERACTIVATE => return PA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => return 1,
        WM_PAINT | WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_LBUTTONDOWN
        | WM_LBUTTONUP | WM_MOUSEMOVE => {
            // The left button: MK_LBUTTON while it moves
            if message == WM_MOUSEMOVE && wparam & 1 == 0 {
                // SAFETY: the arguments are the ones this procedure got
                return unsafe { DefWindowProcW(window, message, wparam, lparam) };
            }
            let handled = STATE.with(|state| {
                let Ok(mut state) = state.try_borrow_mut() else {
                    return false;
                };
                let Some(state) = state.as_mut() else {
                    return false;
                };
                match message {
                    WM_PAINT => state.paint(window),
                    WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEMOVE => {
                        let low = i32::from(lparam as u16 as i16);
                        let high = i32::from((lparam >> 16) as u16 as i16);
                        state.touched(
                            window,
                            u32::MAX,
                            (low, high),
                            message == WM_LBUTTONDOWN,
                            message == WM_LBUTTONUP,
                        );
                    }
                    _ => state.pointer(window, message, (wparam & 0xffff) as u32),
                }
                true
            });
            // Handled: Windows does not make a mouse of the touch
            if handled {
                return 0;
            }
        }
        _ => {}
    }
    // SAFETY: the arguments are the ones this procedure got
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    STATE.with(|state| state.borrow_mut().as_mut().map(f))
}

fn serve(
    (left, top, width, height): (i32, i32, i32, i32),
    epoch: Instant,
    commands: mpsc::Receiver<Command>,
    events: UnboundedSender<Event>,
    ready: mpsc::Sender<Result<(), String>>,
) {
    // SAFETY: affects only this thread; positions are the monitor's own pixels
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let class = wide("PinohubMeasure");
    // SAFETY: no module name means this program's
    let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
    // SAFETY: a zeroed WNDCLASSEXW is filled in below
    let mut description: WNDCLASSEXW = unsafe { std::mem::zeroed() };
    description.cbSize = std::mem::size_of::<WNDCLASSEXW>() as u32;
    description.lpfnWndProc = Some(procedure);
    description.hInstance = instance;
    description.lpszClassName = class.as_ptr();
    // SAFETY: a system cursor
    description.hCursor = unsafe { LoadCursorW(std::ptr::null_mut(), IDC_ARROW) };
    // SAFETY: the description and the name are valid; a class that is there already stays
    unsafe { RegisterClassExW(&description) };
    // SAFETY: the class is registered; no parent, menu or data
    let window = unsafe {
        CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            left,
            top,
            width,
            height,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            instance,
            std::ptr::null(),
        )
    };
    if window.is_null() {
        let _ = ready.send(Err("the test screen could not be opened".to_string()));
        return;
    }
    // SAFETY: the face name ends with 0
    let font = unsafe {
        CreateFontW(
            -(height / 36).max(20),
            0,
            0,
            0,
            FW_NORMAL as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET as u32,
            0,
            0,
            0,
            0,
            wide("Yu Gothic UI").as_ptr(),
        )
    };
    STATE.with(|state| {
        *state.borrow_mut() = Some(State {
            events,
            epoch,
            origin: (left, top),
            size: (width, height),
            title: wide(""),
            line: wide(""),
            drawing: false,
            last: HashMap::new(),
            random: 0x2545_f491,
            moved: 0,
            font,
            // SAFETY: a solid pen and brush of one color
            pen: unsafe { CreatePen(PS_SOLID, 6, rgb(255, 255, 255)) },
            // SAFETY: as above
            background: unsafe { CreateSolidBrush(rgb(32, 32, 32)) },
            saved_pointer: None,
        });
    });
    // SAFETY: the window is this thread's
    unsafe {
        ShowWindow(window, SW_SHOWNOACTIVATE);
        InvalidateRect(window, std::ptr::null(), 0);
    }
    let _ = ready.send(Ok(()));
    // A wait that is as short as it says (the plain ones are rounded to 15.6 ms)
    // SAFETY: no attributes and no name
    let timer = unsafe {
        CreateWaitableTimerExW(
            std::ptr::null(),
            std::ptr::null(),
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            TIMER_ALL_ACCESS,
        )
    };
    let mut animating = false;
    let mut next = Instant::now();
    loop {
        match commands.try_recv() {
            Ok(Command::Text(title, line)) => {
                with(|s| {
                    s.title = wide(&title);
                    s.line = wide(&line);
                });
                if let Some(header) = with(|s| RECT {
                    left: 0,
                    top: 0,
                    right: s.size.0,
                    bottom: s.header_height(),
                }) {
                    // SAFETY: the window is this thread's; the painting happens in the message loop
                    unsafe { InvalidateRect(window, &header, 0) };
                }
            }
            Ok(Command::Animate(on)) => {
                animating = on;
                next = Instant::now();
                if !on {
                    // SAFETY: as above
                    unsafe { InvalidateRect(window, std::ptr::null(), 0) };
                }
            }
            Ok(Command::Draw(on)) => {
                with(|s| {
                    s.drawing = on;
                    s.last.clear();
                });
                // SAFETY: as above
                unsafe { InvalidateRect(window, std::ptr::null(), 0) };
            }
            Ok(Command::Pointer(to)) => {
                with(|s| {
                    if s.saved_pointer.is_none() {
                        let mut now = POINT { x: 0, y: 0 };
                        // SAFETY: `now` is valid for the call
                        if unsafe { GetCursorPos(&mut now) } != 0 {
                            s.saved_pointer = Some(now);
                        }
                    }
                    let target = match to {
                        Some((x, y)) => Some(POINT { x, y }),
                        None => s.saved_pointer.take(),
                    };
                    if let Some(p) = target {
                        if to.is_some() {
                            show_pointer();
                        }
                        let at = s.now();
                        // SAFETY: two numbers
                        unsafe { SetCursorPos(p.x, p.y) };
                        if to.is_some() {
                            let _ = s.events.send(Event::Moved { at });
                        }
                    }
                });
            }
            Ok(Command::Close) | Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => {}
        }
        // SAFETY: a zeroed MSG is what PeekMessageW fills
        let mut message: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: `message` is valid for the calls
        unsafe {
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&message);
            }
        }
        if animating && Instant::now() >= next {
            with(|s| s.moving_patch(window));
            next += STEP;
            if next < Instant::now() {
                next = Instant::now() + STEP;
            }
        }
        // SAFETY: the timer is this thread's; -10_000 is 1 ms from now in 100 ns steps
        unsafe {
            if timer.is_null() {
                MsgWaitForMultipleObjects(0, std::ptr::null(), 0, 1, QS_ALLINPUT);
            } else {
                let due: i64 = -10_000;
                SetWaitableTimer(timer, &due, 0, None, std::ptr::null(), 0);
                MsgWaitForMultipleObjects(1, &timer, 0, 50, QS_ALLINPUT);
            }
        }
    }
    if let Some(Some(p)) = with(|s| s.saved_pointer.take()) {
        // SAFETY: two numbers
        unsafe { SetCursorPos(p.x, p.y) };
    }
    // SAFETY: the window, the timer and the objects are this thread's and are not used after
    unsafe {
        DestroyWindow(window);
        if !timer.is_null() {
            CloseHandle(timer);
        }
        if let Some(state) = STATE.with(|s| s.borrow_mut().take()) {
            DeleteObject(state.font);
            DeleteObject(state.pen);
            DeleteObject(state.background);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::inject::{monitor_pixel, Input, REFUSE_PEN, TOLD_AGAIN};
    use crate::display::protocol::{Pen, PenAction, Touch, TouchAction};
    use crate::display::vdd::Monitor;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::Mutex;
    use windows_sys::Win32::UI::Input::Pointer::{GetPointerPenInfo, POINTER_PEN_INFO};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, FindWindowW, PostMessageW, SetWindowLongPtrW, GWLP_WNDPROC,
        PEN_FLAG_ERASER, PEN_FLAG_INVERTED, PT_PEN, PT_TOUCH, WNDPROC,
    };

    #[derive(Debug, Clone, Copy)]
    struct PenSeen {
        message: u32,
        flags: u32,
        pressure: u32,
        tilt: (i32, i32),
    }

    static PEN_SEEN: Mutex<Vec<PenSeen>> = Mutex::new(Vec::new());
    /// The message and the kind of pointer.
    static POINTERS_SEEN: Mutex<Vec<(u32, i32)>> = Mutex::new(Vec::new());
    /// The message and where in the window.
    static MOUSE_SEEN: Mutex<Vec<(u32, i32, i32)>> = Mutex::new(Vec::new());
    /// The window procedure of the test screen, behind the one that listens.
    static BEFORE: AtomicIsize = AtomicIsize::new(0);

    unsafe extern "system" fn listening(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if matches!(message, WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP) {
            // SAFETY: a zeroed POINTER_INFO is what the call fills
            unsafe {
                let mut info: POINTER_INFO = std::mem::zeroed();
                if GetPointerInfo((wparam & 0xffff) as u32, &mut info) != 0 {
                    POINTERS_SEEN
                        .lock()
                        .unwrap()
                        .push((message, info.pointerType));
                }
            }
            // SAFETY: a zeroed POINTER_PEN_INFO is what the call fills; it fails for a pointer that is not a pen
            unsafe {
                let mut info: POINTER_PEN_INFO = std::mem::zeroed();
                if GetPointerPenInfo((wparam & 0xffff) as u32, &mut info) != 0 {
                    PEN_SEEN.lock().unwrap().push(PenSeen {
                        message,
                        flags: info.penFlags,
                        pressure: info.pressure,
                        tilt: (info.tiltX, info.tiltY),
                    });
                }
            }
        }
        // SAFETY: the procedure the window had, which `SetWindowLongPtrW` gave, and the arguments of this one
        unsafe {
            let before = std::mem::transmute::<isize, WNDPROC>(BEFORE.load(Ordering::SeqCst));
            CallWindowProcW(before, window, message, wparam, lparam)
        }
    }

    /// A window that knows the mouse only, as an app that knows no pen: the pointer messages go to Windows, which
    /// makes the mouse of them (the test screen's own procedure would take them).
    unsafe extern "system" fn mouse_only(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if matches!(message, WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP) {
            // SAFETY: the arguments of this procedure
            return unsafe { DefWindowProcW(window, message, wparam, lparam) };
        }
        // The left button: MK_LBUTTON while it moves
        if matches!(message, WM_LBUTTONDOWN | WM_LBUTTONUP)
            || (message == WM_MOUSEMOVE && wparam & 1 != 0)
        {
            MOUSE_SEEN.lock().unwrap().push((
                message,
                i32::from(lparam as u16 as i16),
                i32::from((lparam >> 16) as u16 as i16),
            ));
        }
        // SAFETY: the procedure the window had, which `SetWindowLongPtrW` gave, and the arguments of this one
        unsafe {
            let before = std::mem::transmute::<isize, WNDPROC>(BEFORE.load(Ordering::SeqCst));
            CallWindowProcW(before, window, message, wparam, lparam)
        }
    }

    fn listen(listener: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT) {
        // SAFETY: the class name ends with 0; the window is of this process, and it lives until the test ends
        unsafe {
            let window = FindWindowW(wide("PinohubMeasure").as_ptr(), std::ptr::null());
            assert!(!window.is_null());
            let before = SetWindowLongPtrW(window, GWLP_WNDPROC, listener as *const () as isize);
            assert_ne!(before, 0);
            // The screen's own, the first time
            let _ = BEFORE.compare_exchange(0, before, Ordering::SeqCst, Ordering::SeqCst);
        }
    }

    fn at(action: PenAction, x: u16, pressure: u16) -> Pen {
        Pen {
            action,
            eraser: false,
            barrel: false,
            barrel2: false,
            x,
            y: 16384,
            pressure,
            tilt_x: 0,
            tilt_y: 0,
        }
    }

    /// Waits for what a window got: how soon it gets it is the machine's.
    fn until(what: &str, done: impl Fn() -> bool) {
        let since = Instant::now();
        while !done() {
            assert!(
                since.elapsed() < Duration::from_secs(5),
                "{what} did not come"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// `middle` runs once the pen is down, `moved` after each move, with the pixel it goes to.
    fn line(input: &Input, middle: impl FnOnce(), moved: impl Fn(i32)) {
        input.pen(at(PenAction::Hover, 16384, 0));
        input.pen(at(PenAction::Down, 16384, 32768));
        std::thread::sleep(Duration::from_millis(100));
        middle();
        for step in 1..=5 {
            let x = 16384 + step * 4000;
            input.pen(at(PenAction::Move, x, 32768));
            std::thread::sleep(Duration::from_millis(20));
            moved(monitor_pixel(x, 0, (0, 0, 800, 600)).0);
        }
        input.pen(at(PenAction::Up, 36384, 0));
        input.pen(at(PenAction::Leave, 36384, 0));
        // Windows keeps touches out for a moment after a pen
        std::thread::sleep(Duration::from_millis(600));
    }

    /// A line in the window that knows the mouse only. Each move is waited for: Windows gives a window which is behind
    /// only the latest of the moves which wait for it.
    fn mouse_line(input: &Input) {
        line(
            input,
            || {},
            |x| {
                until("a move", || {
                    let seen = MOUSE_SEEN.lock().unwrap();
                    seen.iter()
                        .any(|s| s.0 == WM_MOUSEMOVE && (s.1 - x).abs() <= 2)
                });
            },
        );
        until("the button's release", || {
            let seen = MOUSE_SEEN.lock().unwrap();
            seen.iter().any(|s| s.0 == WM_LBUTTONUP)
        });
        assert_mouse_line();
    }

    fn assert_mouse_line() {
        let seen = std::mem::take(&mut *MOUSE_SEEN.lock().unwrap());
        let near = |(x, y): (i32, i32), to: (i32, i32)| (x - to.0).abs() <= 2 && (y - to.1).abs() <= 2;
        let first = seen.first().copied().unwrap_or_default();
        let last = seen.last().copied().unwrap_or_default();
        // The screen is 800x600 at 0,0: a quarter of it, and where the pen was lifted
        assert!(
            first.0 == WM_LBUTTONDOWN && near((first.1, first.2), (200, 150)),
            "{seen:?}"
        );
        assert!(
            last.0 == WM_LBUTTONUP && near((last.1, last.2), (444, 150)),
            "{seen:?}"
        );
    }

    /// For an app that knows no pen, Windows makes the left button of a pen.
    fn a_pen_draws_in_every_app(input: &Input) {
        listen(mouse_only);
        MOUSE_SEEN.lock().unwrap().clear();
        mouse_line(input);
        REFUSE_PEN.store(true, Ordering::SeqCst);
        mouse_line(input);
        REFUSE_PEN.store(false, Ordering::SeqCst);

        listen(listening);
        let came = |message, kind| POINTERS_SEEN.lock().unwrap().contains(&(message, kind));
        // `end`: the kind of the pointer whose lifting ends the line
        let drawn = |end| {
            until("the end of the line", || came(WM_POINTERUP, end));
            let seen = std::mem::take(&mut *POINTERS_SEEN.lock().unwrap());
            let of = |message, kind| seen.iter().any(|s| *s == (message, kind));
            (
                of(WM_POINTERDOWN, PT_PEN),
                of(WM_POINTERDOWN, PT_TOUCH),
                of(WM_POINTERUP, PT_TOUCH),
                seen,
            )
        };
        POINTERS_SEEN.lock().unwrap().clear();
        REFUSE_PEN.store(true, Ordering::SeqCst);
        line(input, || {}, |_| {});
        REFUSE_PEN.store(false, Ordering::SeqCst);
        let (pen, down, up, seen) = drawn(PT_TOUCH);
        assert!(!pen && down && up, "{seen:?}");
        let refuse_once_down = || {
            until("the pen's down", || came(WM_POINTERDOWN, PT_PEN));
            REFUSE_PEN.store(true, Ordering::SeqCst);
        };
        line(input, refuse_once_down, |_| {});
        REFUSE_PEN.store(false, Ordering::SeqCst);
        let (pen, down, up, seen) = drawn(PT_TOUCH);
        assert!(pen && down && up, "{seen:?}");
        line(input, || {}, |_| {});
        let (pen, down, _, seen) = drawn(PT_PEN);
        assert!(pen && !down, "{seen:?}");
    }

    /// Windows ends a pen which is silent for about half a second.
    fn a_pen_arrives_as_a_pen(input: &Input) {
        assert!(input.takes_pen());
        listen(listening);
        let pen = |action, eraser, pressure| Pen {
            action,
            eraser,
            barrel: false,
            barrel2: false,
            x: 32768,
            y: 32768,
            pressure,
            tilt_x: 30,
            tilt_y: -20,
        };
        input.pen(pen(PenAction::Hover, false, 0));
        input.pen(pen(PenAction::Down, false, 32768));
        std::thread::sleep(Duration::from_millis(900));
        input.pen(pen(PenAction::Move, false, 65535));
        std::thread::sleep(Duration::from_millis(50));
        let harder = |s: &PenSeen| s.message == WM_POINTERUPDATE && s.pressure == 1024;
        until("the harder press", || {
            PEN_SEEN.lock().unwrap().iter().any(harder)
        });
        input.pen(pen(PenAction::Up, false, 0));
        input.pen(pen(PenAction::Hover, true, 0));
        input.pen(pen(PenAction::Down, true, 65535));
        input.pen(pen(PenAction::Up, true, 0));
        input.pen(pen(PenAction::Leave, true, 0));
        until("the eraser's lifting", || {
            let seen = PEN_SEEN.lock().unwrap();
            seen.iter()
                .any(|s| s.message == WM_POINTERUP && s.flags & PEN_FLAG_INVERTED != 0)
        });
        std::thread::sleep(Duration::from_millis(500));

        let seen = PEN_SEEN.lock().unwrap().clone();
        let downs: Vec<&PenSeen> = seen
            .iter()
            .filter(|s| s.message == WM_POINTERDOWN)
            .collect();
        let ups = seen.iter().filter(|s| s.message == WM_POINTERUP).count();
        // One contact of each end: none that Windows ended in the silence
        assert_eq!((downs.len(), ups), (2, 2), "{seen:?}");
        assert_eq!(
            (downs[0].pressure, downs[0].tilt),
            (512, (30, -20)),
            "{seen:?}"
        );
        assert_eq!(downs[0].flags, 0, "{seen:?}");
        assert_eq!(
            downs[1].flags & (PEN_FLAG_INVERTED | PEN_FLAG_ERASER),
            PEN_FLAG_INVERTED | PEN_FLAG_ERASER,
            "{seen:?}"
        );
    }

    fn next(canvas: &mut Canvas) -> Event {
        let since = Instant::now();
        loop {
            if let Ok(event) = canvas.events.try_recv() {
                return event;
            }
            assert!(since.elapsed() < Duration::from_secs(5), "nothing came");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn post(message: u32, buttons: WPARAM) {
        // SAFETY: the class name ends with 0; a window that is not there fails the assertion before the post
        unsafe {
            let window = FindWindowW(wide("PinohubMeasure").as_ptr(), std::ptr::null());
            assert!(!window.is_null());
            assert_ne!(PostMessageW(window, message, buttons, (300 << 16) | 400), 0);
        }
    }

    /// Opens a window on the machine that tests.
    #[test]
    fn the_test_screen_opens_and_tells_what_happens_on_it() {
        let mut canvas = Canvas::open((0, 0, 800, 600), Instant::now()).unwrap();
        canvas.send(Command::Text("one".into(), "two".into()));
        canvas.send(Command::Animate(true));
        std::thread::sleep(Duration::from_millis(100));
        canvas.send(Command::Animate(false));
        canvas.send(Command::Pointer(Some((100, 300))));
        assert!(matches!(next(&mut canvas), Event::Moved { .. }));
        canvas.send(Command::Pointer(None));
        std::thread::sleep(Duration::from_millis(100));

        post(WM_LBUTTONDOWN, 1);
        assert!(matches!(
            next(&mut canvas),
            Event::Touched { down: true, .. }
        ));
        assert!(matches!(next(&mut canvas), Event::Painted { .. }));
        post(WM_LBUTTONUP, 0);
        assert!(matches!(
            next(&mut canvas),
            Event::Touched { down: false, .. }
        ));

        canvas.send(Command::Draw(true));
        std::thread::sleep(Duration::from_millis(100));
        for (message, buttons) in [(WM_LBUTTONDOWN, 1), (WM_MOUSEMOVE, 1), (WM_LBUTTONUP, 0)] {
            post(message, buttons);
            assert!(matches!(next(&mut canvas), Event::Touched { .. }));
            assert!(matches!(next(&mut canvas), Event::Painted { .. }));
        }

        // A finger that comes down and does not move gets a frame of its own, without waiting for a `KEEP_ALIVE`:
        // Windows holds it back until a frame follows (`inject`). Not asserted by how soon it is there, which is the
        // machine's. Here, not in a test of its own: one test screen at a time
        let input = Input::new(&Monitor {
            name: String::new(),
            output_index: 0,
            left: 0,
            top: 0,
            width: 800,
            height: 600,
        });
        std::thread::sleep(Duration::from_millis(200));
        while canvas.events.try_recv().is_ok() {}
        let finger = |action| Touch {
            action,
            pointer: 0,
            x: 32768,
            y: 32768,
        };
        input.touch(finger(TouchAction::Down));
        until("a frame after the finger's down", || {
            TOLD_AGAIN.load(Ordering::SeqCst) > 0
        });
        assert!(matches!(
            next(&mut canvas),
            Event::Touched { down: true, .. }
        ));
        input.touch(finger(TouchAction::Up));

        std::thread::sleep(Duration::from_millis(500));
        a_pen_arrives_as_a_pen(&input);
        a_pen_draws_in_every_app(&input);
    }
}
