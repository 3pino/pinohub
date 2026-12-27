//! The touches of the device, as the input of the PC (Windows). The program of a higher privilege (an
//! administrator's window) does not take either way: Windows keeps input from a lower one out.
//!
//! - touch (`InjectTouchInput`): the PC gets them as the touches of a touch screen
//! - the mouse (`SendInput`): when the touch cannot be injected, the touches are the mouse (`touch::Gestures`)

/// Where a place on the monitor (0..=65535 on each side) is on the desktop in pixels, as touch injection wants it.
/// The rectangle is `(left, top, width, height)` in pixels.
pub fn monitor_pixel(x: u16, y: u16, monitor: (i32, i32, i32, i32)) -> (i32, i32) {
    let across = |value: u16, from: i32, size: i32| {
        from + (f64::from(value) / 65535.0 * f64::from((size - 1).max(0))).round() as i32
    };
    (
        across(x, monitor.0, monitor.2),
        across(y, monitor.1, monitor.3),
    )
}

/// Where a place on the monitor (0..=65535 on each side) is on the whole desktop, as `SendInput` wants it
/// (0..=65535 over the virtual desktop). The rectangles are `(left, top, width, height)` in pixels.
pub fn desktop_position(
    x: u16,
    y: u16,
    monitor: (i32, i32, i32, i32),
    desktop: (i32, i32, i32, i32),
) -> (i32, i32) {
    let across = |value: u16, from: i32, size: i32, desktop_from: i32, desktop_size: i32| {
        let pixel = f64::from(from) + f64::from(value) / 65535.0 * f64::from((size - 1).max(0));
        let unit = (pixel - f64::from(desktop_from)) / f64::from((desktop_size - 1).max(1));
        (unit.clamp(0.0, 1.0) * 65535.0).round() as i32
    };
    (
        across(x, monitor.0, monitor.2, desktop.0, desktop.2),
        across(y, monitor.1, monitor.3, desktop.1, desktop.3),
    )
}

#[cfg(windows)]
pub use platform::Input;

#[cfg(windows)]
mod platform {
    use super::*;
    use crate::display::protocol::Touch;
    use crate::display::touch::{Contact, Fingers, Gestures, Mouse, Phase};
    use crate::display::vdd::Monitor;
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_READY, POINT, RECT};
    use windows_sys::Win32::UI::HiDpi::{
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
        MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
        MOUSEINPUT,
    };
    use windows_sys::Win32::UI::Input::Pointer::{
        InitializeTouchInjection, InjectTouchInput, POINTER_FLAG_CANCELED, POINTER_FLAG_DOWN,
        POINTER_FLAG_INCONTACT, POINTER_FLAG_INRANGE, POINTER_FLAG_UP, POINTER_FLAG_UPDATE,
        POINTER_INFO, POINTER_TOUCH_INFO, TOUCH_FEEDBACK_NONE,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, PT_TOUCH, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN, TOUCH_MASK_CONTACTAREA, TOUCH_MASK_ORIENTATION,
    };

    /// The touches of the device, injected the way a touch screen's are, or (when Windows does not take that) as
    /// the mouse. The monitor turns with the device while the touches go on.
    pub struct Input {
        how: How,
    }

    enum How {
        Touch(TouchScreen),
        Mouse(MouseInput),
    }

    struct MouseInput {
        injector: Injector,
        gestures: Mutex<Gestures>,
    }

    impl Input {
        pub fn new(monitor: &Monitor) -> Self {
            let how = match TouchScreen::start(monitor) {
                Ok(screen) => {
                    crate::display::log::line("the touches are injected as a touch screen");
                    How::Touch(screen)
                }
                Err(why) => {
                    crate::display::log::line(&format!(
                        "touch injection is not available ({why}): the touches are the mouse"
                    ));
                    How::Mouse(MouseInput {
                        injector: Injector::new(monitor),
                        gestures: Mutex::new(Gestures::new(monitor.height.max(1) as u32)),
                    })
                }
            };
            Self { how }
        }

        pub fn touch(&self, touch: Touch) {
            match &self.how {
                How::Touch(screen) => screen.send(Message::Touch(touch)),
                How::Mouse(mouse) => {
                    if let Ok(mut gestures) = mouse.gestures.lock() {
                        for step in gestures.handle(touch) {
                            mouse.injector.apply(step);
                        }
                    }
                }
            }
        }

        /// The monitor is another size now (the device turned): the touches are put on it from now on.
        pub fn follow(&self, monitor: &Monitor) {
            match &self.how {
                How::Touch(screen) => screen.send(Message::Follow(rect(monitor))),
                How::Mouse(mouse) => {
                    mouse.injector.follow(monitor);
                    if let Ok(mut gestures) = mouse.gestures.lock() {
                        gestures.set_height(monitor.height.max(1) as u32);
                    }
                }
            }
        }

        /// The device went away in the middle of a touch: the fingers must not stay down.
        pub fn release(&self) {
            match &self.how {
                How::Touch(screen) => screen.send(Message::Release),
                How::Mouse(mouse) => {
                    if let Ok(mut gestures) = mouse.gestures.lock() {
                        for step in gestures.release() {
                            mouse.injector.apply(step);
                        }
                    }
                }
            }
        }
    }

    /// How often a finger that is down is told again (Windows ends one that is silent for about a second).
    const KEEP_ALIVE: Duration = Duration::from_millis(100);
    /// Windows gives a window the finger that came down only with a frame after it, and not with one that follows
    /// within 6 ms (measured; 8 ms is enough). So the finger is told again this long after it came down, or a
    /// finger that does not move would not be there until the next `KEEP_ALIVE` or its lifting. Twice, for a wait
    /// that ends early.
    const AFTER_DOWN: [Duration; 2] = [Duration::from_millis(10), Duration::from_millis(20)];
    /// How many fingers Windows is asked to take at once.
    const MAX_CONTACTS: u32 = 10;
    /// Tries for a frame that came less than 0.1 ms after the one before (Windows says it is not ready), 1 ms apart.
    const NOT_READY_TRIES: u32 = 20;
    /// Failures that are written down (the rest are the same).
    const FAILURES_LOGGED: u32 = 5;

    enum Message {
        Touch(Touch),
        Follow((i32, i32, i32, i32)),
        Release,
    }

    /// Windows' touch injection, on a thread of its own: the fingers are kept alive from there, and what is set up
    /// for injection (the thread's DPI, the injection itself) is in one place. Ends when this is dropped.
    struct TouchScreen {
        messages: mpsc::Sender<Message>,
    }

    impl TouchScreen {
        fn start(monitor: &Monitor) -> Result<Self, String> {
            let (messages, incoming) = mpsc::channel();
            let (ready, started) = mpsc::channel();
            let monitor = rect(monitor);
            std::thread::Builder::new()
                .name("pinohub-touch".into())
                .spawn(move || serve(incoming, ready, monitor))
                .map_err(|e| e.to_string())?;
            match started.recv_timeout(Duration::from_secs(5)) {
                Ok(Ok(())) => Ok(Self { messages }),
                Ok(Err(why)) => Err(why),
                Err(_) => Err("no answer".to_string()),
            }
        }

        fn send(&self, message: Message) {
            let _ = self.messages.send(message);
        }
    }

    fn serve(
        incoming: mpsc::Receiver<Message>,
        ready: mpsc::Sender<Result<(), String>>,
        mut monitor: (i32, i32, i32, i32),
    ) {
        // SAFETY: both only set what is of this thread and this process. Pixels are the monitor's own, whatever the
        // DPI of the app is
        let set_up = unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            InitializeTouchInjection(MAX_CONTACTS, TOUCH_FEEDBACK_NONE)
        };
        if set_up == 0 {
            // SAFETY: no arguments
            let error = unsafe { GetLastError() };
            let _ = ready.send(Err(format!("error {error}")));
            return;
        }
        let _ = ready.send(Ok(()));
        let mut fingers = Fingers::default();
        let mut failures = 0u32;
        // When the fingers are to be told again because one came down
        let mut again: Vec<Instant> = Vec::new();
        loop {
            let wait = again.first().map_or(KEEP_ALIVE, |at| {
                at.saturating_duration_since(Instant::now())
                    .min(KEEP_ALIVE)
            });
            let frame = match incoming.recv_timeout(wait) {
                Ok(Message::Touch(touch)) => fingers.handle(touch),
                // The change of the monitor ends every touch (Windows does it); the state here follows
                Ok(Message::Follow(now)) => {
                    monitor = now;
                    let frame = fingers.release();
                    let _ = inject(&frame, monitor);
                    continue;
                }
                Ok(Message::Release) => fingers.release(),
                Err(RecvTimeoutError::Timeout) => fingers.keep_alive(),
                Err(RecvTimeoutError::Disconnected) => {
                    let _ = inject(&fingers.release(), monitor);
                    return;
                }
            };
            // A frame sent now is late enough for the finger that came down before it
            let now = Instant::now();
            again.retain(|at| *at > now);
            if frame.iter().any(|c| c.phase == Phase::Down) {
                again = AFTER_DOWN.iter().map(|after| now + *after).collect();
            }
            if frame.is_empty() {
                continue;
            }
            if let Err(error) = inject(&frame, monitor) {
                // Windows takes every touch back when one frame is wrong, so what is kept here goes as well
                fingers.release();
                failures += 1;
                if failures <= FAILURES_LOGGED {
                    crate::display::log::line(&format!(
                        "a touch could not be injected: error {error}"
                    ));
                }
            }
        }
    }

    fn flags(phase: Phase) -> u32 {
        match phase {
            Phase::Down => POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_DOWN,
            Phase::Update => POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT | POINTER_FLAG_UPDATE,
            Phase::Up => POINTER_FLAG_UP,
            Phase::Cancel => POINTER_FLAG_UP | POINTER_FLAG_CANCELED,
        }
    }

    fn contact(finger: &Contact, monitor: (i32, i32, i32, i32)) -> POINTER_TOUCH_INFO {
        let (x, y) = monitor_pixel(finger.x, finger.y, monitor);
        POINTER_TOUCH_INFO {
            pointerInfo: POINTER_INFO {
                pointerType: PT_TOUCH,
                pointerId: u32::from(finger.id),
                pointerFlags: flags(finger.phase),
                ptPixelLocation: POINT { x, y },
                ..Default::default()
            },
            // The size of the touch is not known: a point
            touchMask: TOUCH_MASK_CONTACTAREA | TOUCH_MASK_ORIENTATION,
            rcContact: RECT {
                left: x,
                top: y,
                right: x,
                bottom: y,
            },
            ..Default::default()
        }
    }

    /// One frame: every finger that is down. The error is Windows' own.
    fn inject(frame: &[Contact], monitor: (i32, i32, i32, i32)) -> Result<(), u32> {
        if frame.is_empty() {
            return Ok(());
        }
        let contacts: Vec<POINTER_TOUCH_INFO> = frame.iter().map(|c| contact(c, monitor)).collect();
        let mut error = ERROR_NOT_READY;
        for _ in 0..NOT_READY_TRIES {
            // SAFETY: the contacts and how many there are
            if unsafe { InjectTouchInput(contacts.len() as u32, contacts.as_ptr()) } != 0 {
                return Ok(());
            }
            // SAFETY: no arguments
            error = unsafe { GetLastError() };
            if error != ERROR_NOT_READY {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        Err(error)
    }

    /// Moves the mouse over the monitor. The monitor is shared: it turns with the device, while the touches go on.
    pub struct Injector {
        monitor: std::sync::Mutex<(i32, i32, i32, i32)>,
    }

    fn rect(monitor: &Monitor) -> (i32, i32, i32, i32) {
        (monitor.left, monitor.top, monitor.width, monitor.height)
    }

    impl Injector {
        pub fn new(monitor: &Monitor) -> Self {
            Self {
                monitor: std::sync::Mutex::new(rect(monitor)),
            }
        }

        /// The monitor is another size now (the device turned): the touches are put on it from now on.
        pub fn follow(&self, monitor: &Monitor) {
            if let Ok(mut now) = self.monitor.lock() {
                *now = rect(monitor);
            }
        }

        pub fn apply(&self, mouse: Mouse) {
            match mouse {
                Mouse::MoveTo(x, y) => {
                    let (dx, dy) = self.position(x, y);
                    send(
                        dx,
                        dy,
                        0,
                        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                    );
                }
                Mouse::LeftDown => send(0, 0, 0, MOUSEEVENTF_LEFTDOWN),
                Mouse::LeftUp => send(0, 0, 0, MOUSEEVENTF_LEFTUP),
                Mouse::Wheel(delta) => send(0, 0, delta, MOUSEEVENTF_WHEEL),
            }
        }

        fn position(&self, x: u16, y: u16) -> (i32, i32) {
            // SAFETY: GetSystemMetrics takes no pointers
            let desktop = unsafe {
                (
                    GetSystemMetrics(SM_XVIRTUALSCREEN),
                    GetSystemMetrics(SM_YVIRTUALSCREEN),
                    GetSystemMetrics(SM_CXVIRTUALSCREEN),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN),
                )
            };
            let monitor = self.monitor.lock().map_or((0, 0, 1, 1), |m| *m);
            desktop_position(x, y, monitor, desktop)
        }
    }

    fn send(dx: i32, dy: i32, data: i32, flags: u32) {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: data as _,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        // SAFETY: one INPUT, and its size
        unsafe {
            SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_on_a_monitor_is_a_pixel_of_the_desktop() {
        // An extra monitor of 800x1280 right of the main one: its corners are its first and last pixels
        let monitor = (1920, 0, 800, 1280);
        assert_eq!(monitor_pixel(0, 0, monitor), (1920, 0));
        assert_eq!(monitor_pixel(65535, 65535, monitor), (2719, 1279));
        assert_eq!(monitor_pixel(32768, 32768, monitor), (2320, 640));
        // On the left of the main one the origin is negative
        assert_eq!(monitor_pixel(65535, 0, (-800, 0, 800, 1280)), (-1, 0));
        // A monitor of no size is its first pixel
        assert_eq!(monitor_pixel(65535, 65535, (5, 6, 0, 0)), (5, 6));
    }

    #[test]
    fn a_place_on_a_monitor_to_the_right_is_on_the_right_of_the_desktop() {
        // The main monitor 1920x1080 at 0,0 and the extra one 2560x1600 at 1920,0: the desktop 4480x1600
        let monitor = (1920, 0, 2560, 1600);
        let desktop = (0, 0, 4480, 1600);
        // The first pixel of the extra monitor is 1920 of the desktop's last pixel, 4479
        let first = (1920.0_f64 / 4479.0 * 65535.0).round() as i32;
        assert_eq!(desktop_position(0, 0, monitor, desktop), (first, 0));
        let (right, bottom) = desktop_position(65535, 65535, monitor, desktop);
        assert_eq!((right, bottom), (65535, 65535));
        let (middle, _) = desktop_position(32768, 0, monitor, desktop);
        assert!(middle > first && middle < 65535);
    }

    #[test]
    fn a_monitor_on_the_left_of_the_main_one_has_a_negative_origin() {
        // The extra monitor at -2560,0: the desktop starts there
        let monitor = (-2560, 0, 2560, 1600);
        let desktop = (-2560, 0, 4480, 1600);
        assert_eq!(desktop_position(0, 0, monitor, desktop), (0, 0));
        let (right, _) = desktop_position(65535, 0, monitor, desktop);
        // The last pixel of the monitor: 2559 of 4479
        assert_eq!(right, (2559.0_f64 / 4479.0 * 65535.0).round() as i32);
    }
}
