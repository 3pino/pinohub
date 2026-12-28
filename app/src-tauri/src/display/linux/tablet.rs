//! The pen of the device as a pen of this PC: a pen tablet that is made here (`/dev/uinput`), which KWin takes like
//! one that is plugged in, and which is put on the virtual monitor through KWin's D-Bus. The apps get the pressure,
//! the tilt, the eraser and the side buttons.
//!
//! Making input devices needs the user's permission (`permit`): the administrator's password, once
//! (`linux/permit-pen`). It lets every app of the logged-in user make keyboards, mice and pens (not read the ones
//! there are).

use super::super::pen::{contact_pressure, PenFrame, PenPhase};
use evdev::uinput::VirtualDevice;
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, BusType, EventType, InputEvent, InputId, KeyCode,
    PropType, UinputAbsSetup,
};
use std::time::{Duration, Instant};

const NAME: &str = "Pinohub Pen";
const UINPUT: &str = "/dev/uinput";

/// The range of the position and of the pressure, as the device sends them.
const FULL: i32 = 65535;
/// libinput takes a pen as on the screen from 5 % of the pressure range on, and as lifted below 1 %. The device says
/// itself when the pen touches: a contact is never below the first.
const CONTACT: u32 = 3277;
/// Units for one radian of tilt: the values are degrees.
const TILT_UNITS: i32 = 57;
/// What `ABS_DISTANCE` says of a pen that is near. libinput takes a device without it for a worn pen whose
/// pressure does not start at 0, and moves its thresholds.
const NEAR: i32 = 10;

/// How long KWin may take to list the tablet.
const LISTED: Duration = Duration::from_secs(3);

/// Whether this user may make input devices.
pub fn allowed() -> bool {
    let path = c"/dev/uinput";
    // SAFETY: a string that ends with 0
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

/// Gives the logged-in user `/dev/uinput`, and loads its module at every start (the package puts it there).
const PERMIT: &str = "/usr/lib/pinohub/permit-pen";

/// Asks for the administrator's password and gives the user `/dev/uinput`. Blocks.
pub fn permit() -> Result<(), String> {
    super::elevated(PERMIT)?;
    // The permission is put on the device a moment after the rule
    let until = Instant::now() + Duration::from_secs(5);
    while !allowed() {
        if Instant::now() >= until {
            return Err("ペンの権限を設定できませんでした".to_string());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    crate::display::log::line("the user allowed the pen");
    Ok(())
}

/// The pen tablet. It goes when this is dropped.
pub struct Tablet {
    device: VirtualDevice,
    /// Its name among the event devices (`event7`), which KWin lists it by.
    sysname: String,
}

impl Tablet {
    pub fn new() -> Result<Self, String> {
        let failed = |e: std::io::Error| format!("{UINPUT}: {e}");
        let keys: AttributeSet<KeyCode> = [
            KeyCode::BTN_TOOL_PEN,
            KeyCode::BTN_TOOL_RUBBER,
            KeyCode::BTN_TOUCH,
            KeyCode::BTN_STYLUS,
            KeyCode::BTN_STYLUS2,
        ]
        .into_iter()
        .collect();
        // The pen draws on the screen itself
        let direct: AttributeSet<PropType> = [PropType::DIRECT].into_iter().collect();
        // A resolution is required of the position; the size it makes is not used on a screen
        let axis = |code, minimum, maximum, resolution| {
            UinputAbsSetup::new(code, AbsInfo::new(0, minimum, maximum, 0, 0, resolution))
        };
        let mut device = VirtualDevice::builder()
            .map_err(failed)?
            .name(NAME)
            .input_id(InputId::new(BusType::BUS_VIRTUAL, 0x5048, 0x0001, 1))
            .with_properties(&direct)
            .map_err(failed)?
            .with_keys(&keys)
            .map_err(failed)?
            .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_X, 0, FULL, 200))
            .map_err(failed)?
            .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_Y, 0, FULL, 200))
            .map_err(failed)?
            .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_PRESSURE, 0, FULL, 0))
            .map_err(failed)?
            .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_DISTANCE, 0, 255, 0))
            .map_err(failed)?
            .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_TILT_X, -90, 90, TILT_UNITS))
            .map_err(failed)?
            .with_absolute_axis(&axis(AbsoluteAxisCode::ABS_TILT_Y, -90, 90, TILT_UNITS))
            .map_err(failed)?
            .build()
            .map_err(failed)?;
        let sysname = event_name(&mut device)?;
        Ok(Self { device, sysname })
    }

    /// Puts the tablet on the monitor `output`. Blocks while KWin takes the device up.
    pub fn put_on(&self, output: &str) -> Result<(), String> {
        let failed = |e: zbus::Error| format!("KDE の入力の設定を変えられません（{e}）");
        let bus = zbus::blocking::Connection::session().map_err(failed)?;
        let path = format!("/org/kde/KWin/InputDevice/{}", self.sysname);
        let set = |value: &str| {
            bus.call_method(
                Some("org.kde.KWin"),
                path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &(
                    "org.kde.KWin.InputDevice",
                    "outputName",
                    zbus::zvariant::Value::from(value),
                ),
            )
            .map(|_| ())
        };
        let until = Instant::now() + LISTED;
        // Empty first: KWin does nothing when the name is the one it has, and the monitor of that name may be a
        // new one
        while let Err(why) = set("") {
            if Instant::now() >= until {
                return Err(failed(why));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        set(output).map_err(failed)
    }

    /// Says once that a pen came near and left. Until libinput has seen a tablet's pen leave, it takes a pen that is
    /// silent for 50 ms as gone (it is made for tablets that never say it). To be done when KWin has the tablet.
    pub fn greet(&mut self) -> std::io::Result<()> {
        let key = |value| InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_PEN.0, value);
        self.device.emit(&[key(1)])?;
        self.device.emit(&[key(0)])
    }

    /// Its name among the event devices.
    pub fn sysname(&self) -> &str {
        &self.sysname
    }

    /// Tells the PC what the pen does.
    pub fn tell(&mut self, frame: &PenFrame) -> std::io::Result<()> {
        self.device.emit(&events(frame))
    }
}

/// Writes down what KWin says it has of the tablet `sysname`: whether it takes it for a pen, and where it puts it.
/// Asked on a thread of its own, as this is called where nothing may wait.
pub fn log_kwin(sysname: &str) {
    let sysname = sysname.to_string();
    let _ = std::thread::Builder::new()
        .name("pinohub-pen-kwin".into())
        .spawn(move || {
            let line = kwin_has(&sysname).unwrap_or_else(|why| {
                format!("KWin does not say what it has of the pen tablet ({sysname}): {why}")
            });
            crate::display::log::line(&line);
        });
}

fn kwin_has(sysname: &str) -> zbus::Result<String> {
    let bus = zbus::blocking::Connection::session()?;
    let device = zbus::blocking::Proxy::new(
        &bus,
        "org.kde.KWin",
        format!("/org/kde/KWin/InputDevice/{sysname}"),
        "org.kde.KWin.InputDevice",
    )?;
    Ok(format!(
        "KWin has the pen tablet ({sysname}): enabled {}, a pen tool {}, on \"{}\", over every screen {}",
        device.get_property::<bool>("enabled")?,
        device.get_property::<bool>("tabletTool")?,
        device.get_property::<String>("outputName")?,
        device.get_property::<bool>("mapToWorkspace")?,
    ))
}

/// The name of the device's event node, which is there a moment after the device.
fn event_name(device: &mut VirtualDevice) -> Result<String, String> {
    let until = Instant::now() + LISTED;
    loop {
        let found = device
            .enumerate_dev_nodes_blocking()
            .ok()
            .and_then(|nodes| {
                nodes
                    .filter_map(Result::ok)
                    .filter_map(|p| p.file_name()?.to_str().map(str::to_string))
                    .find(|name| name.starts_with("event"))
            });
        if let Some(name) = found {
            return Ok(name);
        }
        if Instant::now() >= until {
            return Err("the pen tablet has no event node".to_string());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The pressure of a contact: from where libinput takes it as one, to the full.
fn pressure(frame: &PenFrame) -> i32 {
    match frame.phase {
        PenPhase::Down | PenPhase::Update => {
            (CONTACT + contact_pressure(frame.pressure, FULL as u32 - CONTACT)) as i32
        }
        _ => 0,
    }
}

/// The events of one frame of the pen (the end of the frame is put after them by `emit`).
fn events(frame: &PenFrame) -> Vec<InputEvent> {
    let abs =
        |code: AbsoluteAxisCode, value: i32| InputEvent::new(EventType::ABSOLUTE.0, code.0, value);
    let key = |code: KeyCode, on: bool| InputEvent::new(EventType::KEY.0, code.0, i32::from(on));
    let tool = if frame.eraser {
        KeyCode::BTN_TOOL_RUBBER
    } else {
        KeyCode::BTN_TOOL_PEN
    };
    let near = !matches!(frame.phase, PenPhase::Cancel | PenPhase::Leave);
    let contact = matches!(frame.phase, PenPhase::Down | PenPhase::Update);
    vec![
        abs(AbsoluteAxisCode::ABS_X, i32::from(frame.x)),
        abs(AbsoluteAxisCode::ABS_Y, i32::from(frame.y)),
        abs(AbsoluteAxisCode::ABS_TILT_X, i32::from(frame.tilt_x)),
        abs(AbsoluteAxisCode::ABS_TILT_Y, i32::from(frame.tilt_y)),
        abs(AbsoluteAxisCode::ABS_PRESSURE, pressure(frame)),
        abs(
            AbsoluteAxisCode::ABS_DISTANCE,
            if contact { 0 } else { NEAR },
        ),
        key(tool, near),
        key(KeyCode::BTN_STYLUS, near && frame.barrel),
        key(KeyCode::BTN_STYLUS2, near && frame.barrel2),
        key(KeyCode::BTN_TOUCH, contact),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(phase: PenPhase, pressure: u16) -> PenFrame {
        PenFrame {
            phase,
            x: 100,
            y: 200,
            pressure,
            tilt_x: -30,
            tilt_y: 45,
            eraser: false,
            barrel: true,
            barrel2: false,
        }
    }

    fn value(events: &[InputEvent], kind: EventType, code: u16) -> i32 {
        events
            .iter()
            .find(|e| e.event_type() == kind && e.code() == code)
            .map(InputEvent::value)
            .expect("the event is there")
    }

    #[test]
    fn a_contact_presses_from_where_libinput_takes_it() {
        assert_eq!(pressure(&frame(PenPhase::Down, 0)), CONTACT as i32 + 1);
        assert_eq!(pressure(&frame(PenPhase::Update, u16::MAX)), FULL);
        assert!(pressure(&frame(PenPhase::Update, 32768)) > FULL / 2);
        assert_eq!(pressure(&frame(PenPhase::Hover, 40000)), 0);
        // The 5 % of libinput
        assert!(CONTACT as i64 * 100 >= 5 * i64::from(FULL));
    }

    #[test]
    fn a_frame_says_where_the_pen_is_and_what_it_does() {
        let down = events(&frame(PenPhase::Down, 1000));
        let key = |events: &[InputEvent], code: KeyCode| value(events, EventType::KEY, code.0);
        let abs = |events: &[InputEvent], code: AbsoluteAxisCode| {
            value(events, EventType::ABSOLUTE, code.0)
        };
        assert_eq!(abs(&down, AbsoluteAxisCode::ABS_X), 100);
        assert_eq!(abs(&down, AbsoluteAxisCode::ABS_TILT_X), -30);
        assert_eq!(abs(&down, AbsoluteAxisCode::ABS_TILT_Y), 45);
        assert_eq!(key(&down, KeyCode::BTN_TOOL_PEN), 1);
        assert_eq!(key(&down, KeyCode::BTN_TOUCH), 1);
        assert_eq!(key(&down, KeyCode::BTN_STYLUS), 1);
        let gone = events(&frame(PenPhase::Leave, 0));
        assert_eq!(key(&gone, KeyCode::BTN_TOOL_PEN), 0);
        assert_eq!(key(&gone, KeyCode::BTN_TOUCH), 0);
        assert_eq!(key(&gone, KeyCode::BTN_STYLUS), 0);
        let eraser = events(&PenFrame {
            eraser: true,
            ..frame(PenPhase::Hover, 0)
        });
        assert_eq!(key(&eraser, KeyCode::BTN_TOOL_RUBBER), 1);
        assert_eq!(key(&eraser, KeyCode::BTN_TOUCH), 0);
        assert_eq!(abs(&eraser, AbsoluteAxisCode::ABS_DISTANCE), NEAR);
    }
}
