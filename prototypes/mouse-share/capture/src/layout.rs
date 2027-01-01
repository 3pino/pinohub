//! Finds out whether the keyboard of this PC is set to the Japanese (JIS) or the US layout, from what the OS makes
//! of the key right of P: `@` on JIS, `[` on US. It follows the OS setting, not the printing on the keys, because the
//! same keys should give the same characters on the other device.

#[cfg(target_os = "linux")]
pub use linux::{button_held, Layouts};
#[cfg(windows)]
pub use windows_impl::{button_held, Layouts};

#[cfg(target_os = "linux")]
mod linux {
    use std::error::Error;

    use wayland_client::globals::{registry_queue_init, GlobalListContents};
    use wayland_client::protocol::{wl_keyboard, wl_registry, wl_seat};
    use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum};
    use xkbcommon::xkb;

    /// KEY_LEFTBRACE in xkb numbering (evdev 26 + 8).
    const RIGHT_OF_P: u32 = 34;

    #[derive(Default)]
    struct State {
        keymap: Option<xkb::Keymap>,
    }

    pub struct Layouts {
        queue: EventQueue<State>,
        state: State,
        _connection: Connection,
        group: u32,
        shown: Option<String>,
    }

    impl Layouts {
        pub fn new() -> Result<Self, Box<dyn Error>> {
            let connection = Connection::connect_to_env()?;
            let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
            let seat: wl_seat::WlSeat = globals.bind(&queue.handle(), 1..=7, ())?;
            seat.get_keyboard(&queue.handle(), ());
            let mut state = State::default();
            queue.roundtrip(&mut state)?;
            Ok(Self {
                queue,
                state,
                _connection: connection,
                group: 0,
                shown: None,
            })
        }

        /// The layout of the group, when it is not the one already told.
        pub fn current(&mut self, group: Option<u32>) -> Option<String> {
            // a changed keymap arrives on this connection
            let _ = self.queue.roundtrip(&mut self.state);
            self.group = group.unwrap_or(self.group);
            let keymap = self.state.keymap.as_ref()?;
            let syms = keymap.key_get_syms_by_level(xkb::Keycode::new(RIGHT_OF_P), self.group, 0);
            let kind = if syms.contains(&xkb::Keysym::at) {
                "jis"
            } else {
                "us"
            };
            let text = format!(
                "{kind} (group {} of {}: {})",
                self.group,
                keymap.num_layouts(),
                keymap.layout_get_name(self.group)
            );
            if self.shown.as_ref() == Some(&text) {
                return None;
            }
            self.shown = Some(text.clone());
            Some(text)
        }
    }

    /// The compositor does not give the pointer to the edge surface during a drag, so nothing is checked here.
    pub fn button_held() -> bool {
        false
    }

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_seat::WlSeat, ()> for State {
        fn event(
            _: &mut Self,
            _: &wl_seat::WlSeat,
            _: wl_seat::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
        fn event(
            state: &mut Self,
            _: &wl_keyboard::WlKeyboard,
            event: wl_keyboard::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_keyboard::Event::Keymap {
                format: WEnum::Value(wl_keyboard::KeymapFormat::XkbV1),
                fd,
                size,
            } = event
            {
                let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
                // SAFETY: the fd is the keymap the compositor just handed over, of that size
                let keymap = unsafe {
                    xkb::Keymap::new_from_fd(
                        &context,
                        fd,
                        size as usize,
                        xkb::KEYMAP_FORMAT_TEXT_V1,
                        xkb::KEYMAP_COMPILE_NO_FLAGS,
                    )
                };
                state.keymap = keymap.ok().flatten();
            }
        }
    }
}

#[cfg(windows)]
mod windows_impl {
    use std::error::Error;

    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetKeyboardLayout, GetKeyboardType, MapVirtualKeyExW, ToUnicodeEx, MAPVK_VSC_TO_VK_EX,
        VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

    /// The scan code of the key right of P.
    const RIGHT_OF_P: u32 = 0x1A;
    /// ToUnicodeEx flag that leaves the keyboard state (dead keys) of the foreground program alone.
    const KEEP_STATE: u32 = 4;

    pub struct Layouts;

    impl Layouts {
        pub fn new() -> Result<Self, Box<dyn Error>> {
            Ok(Self)
        }

        pub fn current(&mut self, _group: Option<u32>) -> Option<String> {
            // SAFETY: plain queries; the buffers outlive the calls
            unsafe {
                // the layout belongs to the thread that has the focus
                let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
                let layout = GetKeyboardLayout(thread);
                let key = MapVirtualKeyExW(RIGHT_OF_P, MAPVK_VSC_TO_VK_EX, Some(layout));
                let mut text = [0u16; 8];
                let length = ToUnicodeEx(key, RIGHT_OF_P, &[0; 256], &mut text, KEEP_STATE, Some(layout));
                let text = String::from_utf16_lossy(&text[..length.clamp(0, 8) as usize]);
                let kind = if text == "@" { "jis" } else { "us" };
                Some(format!(
                    "{kind} (key {text:?}, hkl {:08x}, keyboard type {}.{})",
                    layout.0 as usize,
                    GetKeyboardType(0),
                    GetKeyboardType(1)
                ))
            }
        }
    }

    /// A drag to the edge must not cross: the other device never got the button down.
    pub fn button_held() -> bool {
        // SAFETY: a plain query
        [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
            .iter()
            .any(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } < 0)
    }
}
