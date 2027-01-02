//! What the capture asks KDE Plasma.

use std::fs::File;
use std::os::fd::{AsFd, FromRawFd};
use std::time::Duration;

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region, wl_registry, wl_seat,
    wl_shm, wl_shm_pool, wl_surface,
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

/// KWin ends the capture itself when the input goes elsewhere, as on a locked screen.
pub fn elsewhere() -> bool {
    false
}

/// Every key has its release here.
pub fn releases(_key: u32, _jis: bool) -> bool {
    true
}

/// The compositor does not give the pointer to the edge's surface during a drag.
pub fn button_held() -> bool {
    false
}

/// A held modifier may cross: the window which saw it go down loses the keyboard, so none keeps it down.
pub fn modifier_held() -> bool {
    false
}

/// Not watched here: a capture's surface goes with its screen.
pub fn screens() -> [i32; 5] {
    [0; 5]
}

/// Wayland does not say where the pointer left.
pub fn ratio(_side: &str) -> Option<f64> {
    None
}

/// Calls `clear` once the pointer is on none of these edges, which is at once where it is on none. A capture's
/// surface which appears under a resting pointer gets it at once, and would take the input though nobody moved.
/// Only the compositor knows where the pointer is, and it tells a surface which appears there: one of this program
/// looks first, takes nothing, and waits for the pointer to leave.
pub fn when_clear(
    sides: Vec<&'static str>,
    clear: impl FnOnce(Result<(), String>) + Send + 'static,
) {
    std::thread::spawn(move || {
        clear(
            wait_until_clear(&sides)
                .map_err(|why| format!("cannot see where the pointer is: {why}")),
        );
    });
}

fn wait_until_clear(sides: &[&str]) -> Result<(), Box<dyn std::error::Error>> {
    use zwlr_layer_surface_v1::Anchor;

    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Look>(&connection)?;
    let handle = queue.handle();
    let compositor: wl_compositor::WlCompositor = globals.bind(&handle, 1..=4, ())?;
    let shell: ZwlrLayerShellV1 = globals.bind(&handle, 1..=4, ())?;
    let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=5, ())?;
    let _pointer = seat.get_pointer(&handle, ());
    let mut look = Look {
        shm: globals.bind(&handle, 1..=1, ())?,
        on: false,
        failed: None,
    };
    let mut surfaces = Vec::new();
    for global in globals.contents().clone_list() {
        if global.interface != "wl_output" {
            continue;
        }
        let output: wl_output::WlOutput = globals.registry().bind(global.name, 1, &handle, ());
        for side in sides {
            let surface = compositor.create_surface(&handle, ());
            let layer = shell.get_layer_surface(
                &surface,
                Some(&output),
                zwlr_layer_shell_v1::Layer::Overlay,
                "pinohub-share".into(),
                &handle,
                surface.clone(),
            );
            let (anchor, width, height) = match *side {
                "left" => (Anchor::Left | Anchor::Top | Anchor::Bottom, 1, 0),
                "right" => (Anchor::Right | Anchor::Top | Anchor::Bottom, 1, 0),
                "top" => (Anchor::Top | Anchor::Left | Anchor::Right, 0, 1),
                _ => (Anchor::Bottom | Anchor::Left | Anchor::Right, 0, 1),
            };
            layer.set_anchor(anchor);
            layer.set_size(width, height);
            layer.set_exclusive_zone(-1);
            surface.commit();
            surfaces.push((layer, surface));
        }
    }
    // The surfaces are configured, then on the screen, then the pointer is told: a turn of the compositor each
    for _ in 0..3 {
        queue.roundtrip(&mut look)?;
    }
    if let Some(why) = look.failed.take() {
        return Err(why.into());
    }
    while look.on {
        queue.blocking_dispatch(&mut look)?;
    }
    // Gone before the capture's surfaces come
    for (layer, surface) in surfaces {
        layer.destroy();
        surface.destroy();
    }
    queue.roundtrip(&mut look)?;
    Ok(())
}

/// A see-through buffer of this size.
fn blank<D>(
    shm: &wl_shm::WlShm,
    width: u32,
    height: u32,
    handle: &QueueHandle<D>,
) -> std::io::Result<wl_buffer::WlBuffer>
where
    D: Dispatch<wl_shm_pool::WlShmPool, ()> + Dispatch<wl_buffer::WlBuffer, ()> + 'static,
{
    let size = width * height * 4;
    // SAFETY: a plain call; the descriptor is owned by the File from here on
    let memory = unsafe {
        let fd = libc::memfd_create(c"pinohub-share".as_ptr(), libc::MFD_CLOEXEC);
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        File::from_raw_fd(fd)
    };
    memory.set_len(size.into())?;
    let pool = shm.create_pool(memory.as_fd(), size as i32, handle, ());
    let (width, height) = (width as i32, height as i32);
    let format = wl_shm::Format::Argb8888;
    let buffer = pool.create_buffer(0, width, height, width * 4, format, handle, ());
    pool.destroy();
    Ok(buffer)
}

/// KWin leaves the keyboard on the capture's surface when that stops asking for it: what is typed would go nowhere
/// until a click. A surface of one pixel which takes the keyboard and goes again makes KWin give it to the window
/// which had it. The capture's own surfaces stay: a new one under the pointer would take the input at once.
pub fn keyboard_back() -> Result<(), String> {
    take_and_leave().map_err(|why| format!("the keyboard may need a click to come back: {why}"))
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

    surface.attach(Some(&blank(&shm, 1, 1, &handle)?), 0, 0);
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
    if !flash.focused {
        return Err("the surface did not get the keyboard".into());
    }
    Ok(())
}

struct Look {
    shm: wl_shm::WlShm,
    /// The pointer is on one of the surfaces.
    on: bool,
    /// A surface could not be shown.
    failed: Option<String>,
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Look {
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

impl Dispatch<wl_pointer::WlPointer, ()> for Look {
    fn event(
        look: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter { .. } => look.on = true,
            wl_pointer::Event::Leave { .. } => look.on = false,
            _ => {}
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, wl_surface::WlSurface> for Look {
    fn event(
        look: &mut Self,
        layer: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        surface: &wl_surface::WlSurface,
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                layer.ack_configure(serial);
                match blank(&look.shm, width, height, handle) {
                    Ok(buffer) => {
                        surface.attach(Some(&buffer), 0, 0);
                        surface.commit();
                    }
                    Err(why) => look.failed = Some(why.to_string()),
                }
            }
            // Its screen is gone
            zwlr_layer_surface_v1::Event::Closed => look.on = false,
            _ => {}
        }
    }
}

delegate_noop!(Look: ignore wl_buffer::WlBuffer);
delegate_noop!(Look: ignore wl_compositor::WlCompositor);
delegate_noop!(Look: ignore wl_output::WlOutput);
delegate_noop!(Look: ignore wl_seat::WlSeat);
delegate_noop!(Look: ignore wl_shm::WlShm);
delegate_noop!(Look: ignore wl_shm_pool::WlShmPool);
delegate_noop!(Look: ignore wl_surface::WlSurface);
delegate_noop!(Look: ignore ZwlrLayerShellV1);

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
