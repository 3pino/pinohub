//! What the capture asks KDE Plasma.

use std::fs::File;
use std::os::fd::{AsFd, FromRawFd};
use std::time::Duration;

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_keyboard, wl_region, wl_registry, wl_seat, wl_shm, wl_shm_pool,
    wl_surface,
};
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{self, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, ZwlrLayerSurfaceV1},
};

/// The layout which is in use is a Japanese one. KDE is asked each time: the compositor does not tell a switch to
/// a program which already runs through the capture.
pub fn jis() -> bool {
    // Outside the tokio runtime of the caller, as a blocking call must be
    std::thread::scope(|scope| scope.spawn(layout).join())
        .ok()
        .and_then(Result::ok)
        .is_some_and(|name| name == "jp")
}

fn layout() -> zbus::Result<String> {
    let bus = zbus::blocking::Connection::session()?;
    let keyboard = zbus::blocking::Proxy::new(
        &bus,
        "org.kde.keyboard",
        "/Layouts",
        "org.kde.KeyboardLayouts",
    )?;
    let index: u32 = keyboard.call("getLayout", &())?;
    // The short name, the variant's name and the long name of each
    let layouts: Vec<(String, String, String)> = keyboard.call("getLayoutsList", &())?;
    Ok(layouts
        .into_iter()
        .nth(index as usize)
        .map(|(short, ..)| short)
        .unwrap_or_default())
}

/// Every key has its release here.
pub fn releases(_key: u32, _jis: bool) -> bool {
    true
}

/// The compositor does not give the pointer to the edge's surface during a drag.
pub fn button_held() -> bool {
    false
}

/// Wayland tells them when the capture gets the keyboard (`Modifiers`).
pub fn modifiers_down() -> Vec<u32> {
    Vec::new()
}

/// Wayland does not say where the pointer left.
pub fn ratio(_side: &str) -> Option<f64> {
    None
}

/// KWin leaves the keyboard on the capture's surface when that stops asking for it: what is typed would go nowhere
/// until a click. A surface of one pixel which takes the keyboard and goes again makes KWin give it to the window
/// which had it. The capture's own surfaces stay: a new one under the pointer would take the input at once.
pub fn keyboard_back() {
    if let Err(why) = take_and_leave() {
        eprintln!("the keyboard may need a click to come back: {why}");
    }
}

fn take_and_leave() -> Result<(), Box<dyn std::error::Error>> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Flash>(&connection)?;
    let handle = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&handle, 1..=4, ())?;
    let shm: wl_shm::WlShm = globals.bind(&handle, 1..=1, ())?;
    let shell: ZwlrLayerShellV1 = globals.bind(&handle, 1..=4, ())?;
    let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=5, ())?;
    let _keyboard = seat.get_keyboard(&handle, ());

    let surface = compositor.create_surface(&handle, ());
    // It takes no pointer
    surface.set_input_region(Some(&compositor.create_region(&handle, ())));
    let layer = shell.get_layer_surface(
        &surface,
        None,
        zwlr_layer_shell_v1::Layer::Overlay,
        "pinohub-share".into(),
        &handle,
        (),
    );
    layer.set_size(1, 1);
    layer.set_keyboard_interactivity(zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive);
    surface.commit();
    let mut flash = Flash::default();
    queue.roundtrip(&mut flash)?;
    if !flash.configured {
        return Err("the surface was not configured".into());
    }

    // SAFETY: a plain call; the descriptor is owned by the File from here on
    let pixel = unsafe {
        let fd = libc::memfd_create(c"pinohub-share".as_ptr(), libc::MFD_CLOEXEC);
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        File::from_raw_fd(fd)
    };
    pixel.set_len(4)?;
    let pool = shm.create_pool(pixel.as_fd(), 4, &handle, ());
    let buffer = pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Argb8888, &handle, ());
    surface.attach(Some(&buffer), 0, 0);
    surface.commit();
    // The keyboard comes once the surface is on the screen; where it never does (a locked screen), there is
    // nothing to give back
    for _ in 0..20 {
        queue.roundtrip(&mut flash)?;
        if flash.focused {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    layer.destroy();
    surface.destroy();
    queue.roundtrip(&mut flash)?;
    Ok(())
}

#[derive(Default)]
struct Flash {
    configured: bool,
    focused: bool,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Flash {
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

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Flash {
    fn event(
        flash: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_keyboard::Event::Enter { .. } = event {
            flash.focused = true;
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for Flash {
    fn event(
        flash: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_layer_surface_v1::Event::Configure { serial, .. } = event {
            layer.ack_configure(serial);
            flash.configured = true;
        }
    }
}

delegate_noop!(Flash: ignore wl_buffer::WlBuffer);
delegate_noop!(Flash: ignore wl_compositor::WlCompositor);
delegate_noop!(Flash: ignore wl_region::WlRegion);
delegate_noop!(Flash: ignore wl_seat::WlSeat);
delegate_noop!(Flash: ignore wl_shm::WlShm);
delegate_noop!(Flash: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Flash: ignore wl_surface::WlSurface);
delegate_noop!(Flash: ignore ZwlrLayerShellV1);
