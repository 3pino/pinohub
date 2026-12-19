//! The mouse of the PC, moved by the touches of the device (Windows: `SendInput`). The program of a higher
//! privilege (an administrator's window) does not take it: Windows keeps input from a lower one out.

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
pub use platform::Injector;

#[cfg(windows)]
mod platform {
    use super::*;
    use crate::display::touch::Mouse;
    use crate::display::vdd::Monitor;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
        MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL,
        MOUSEINPUT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };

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
