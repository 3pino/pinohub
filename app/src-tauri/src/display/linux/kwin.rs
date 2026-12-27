//! The connection to KWin (KDE Plasma 6 on Wayland): the virtual monitor (`zkde_screencast_unstable_v1`, whose
//! picture is a PipeWire node) and the touches (`org_kde_kwin_fake_input`). KWin gives these two to a program whose
//! `.desktop` file asks for them (`X-KDE-Wayland-Interfaces`, `linux/pinohub-app.desktop`), without a dialog.
//!
//! The virtual monitor is there as long as its stream is: it goes when the stream is closed, and when this program
//! ends however it ends. KDE remembers its place and its scale by its name, so the same name is used for the same
//! device.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use wayland_client::globals::{registry_queue_init, GlobalList, GlobalListContents};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_output::{self, WlOutput};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_manager_v1::ZxdgOutputManagerV1;
use wayland_protocols::xdg::xdg_output::zv1::client::zxdg_output_v1::{self, ZxdgOutputV1};
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;
use wayland_protocols_plasma::screencast::v1::client::zkde_screencast_stream_unstable_v1::{
    self, ZkdeScreencastStreamUnstableV1,
};
use wayland_protocols_plasma::screencast::v1::client::zkde_screencast_unstable_v1::ZkdeScreencastUnstableV1;

const SCREENCAST: &str = "zkde_screencast_unstable_v1";
const FAKE_INPUT: &str = "org_kde_kwin_fake_input";
/// The virtual monitor (`stream_virtual_output`) and the touches of the fake input are there from these on.
const SCREENCAST_SINCE: u32 = 2;
const FAKE_INPUT_SINCE: u32 = 2;
/// The pointer is in the picture.
const POINTER_EMBEDDED: u32 = 2;
/// How long KWin may take to make the monitor.
const MAKE: Duration = Duration::from_secs(10);
/// How long it is waited for a monitor that was closed to be gone.
const GONE: Duration = Duration::from_secs(3);

/// What KWin calls a virtual output: this, then the name it was made with.
pub const OUTPUT_PREFIX: &str = "Virtual-";

/// Whether the compositor of this session is KWin of Plasma 6 and gives this program what the screen needs.
pub fn available() -> bool {
    // Plasma 5 has the same calls in another shape, and is not supported
    if std::env::var("KDE_SESSION_VERSION").is_ok_and(|v| v == "4" || v == "5") {
        return false;
    }
    let Ok(connection) = Connection::connect_to_env() else {
        return false;
    };
    let Ok((globals, _queue)) = registry_queue_init::<State>(&connection) else {
        return false;
    };
    let has = |interface: &str, since: u32| {
        globals.contents().with_list(|list| {
            list.iter()
                .any(|g| g.interface == interface && g.version >= since)
        })
    };
    has(SCREENCAST, SCREENCAST_SINCE) && has(FAKE_INPUT, FAKE_INPUT_SINCE)
}

/// A monitor of the desktop, in the desktop's (logical) coordinates.
#[derive(Debug, Clone, Default)]
struct Output {
    name: String,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

#[derive(Default)]
struct Seen {
    /// By the number of the global.
    outputs: HashMap<u32, Output>,
    /// The number of the stream that is meant: events of one before are left.
    stream: u32,
    node: Option<u32>,
    failed: Option<String>,
    closed: bool,
    /// The connection ended (KWin went away).
    lost: bool,
}

#[derive(Default)]
struct Shared {
    seen: Mutex<Seen>,
    changed: Condvar,
    stop: AtomicBool,
}

impl Shared {
    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, change: impl FnOnce(&mut Seen)) {
        change(&mut self.seen());
        self.changed.notify_all();
    }

    /// Waits until `done` says so, for at most `limit`; what it said last.
    fn wait<T>(&self, limit: Duration, mut done: impl FnMut(&Seen) -> Option<T>) -> Option<T> {
        let until = Instant::now() + limit;
        let mut seen = self.seen();
        loop {
            if let Some(value) = done(&seen) {
                return Some(value);
            }
            let left = until.checked_duration_since(Instant::now())?;
            (seen, _) = self
                .changed
                .wait_timeout(seen, left)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// What the thread that reads KWin's events keeps.
#[derive(Default)]
struct State {
    shared: Arc<Shared>,
    positions: Option<ZxdgOutputManagerV1>,
}

impl State {
    fn add_output(
        &mut self,
        registry: &WlRegistry,
        name: u32,
        version: u32,
        qh: &QueueHandle<Self>,
    ) {
        let output: WlOutput = registry.bind(name, version.min(4), qh, name);
        if let Some(positions) = &self.positions {
            positions.get_xdg_output(&output, qh, name);
        }
        self.shared.change(|seen| {
            seen.outputs.entry(name).or_default();
        });
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } if interface == WlOutput::interface().name => {
                state.add_output(registry, name, version, qh);
            }
            wl_registry::Event::GlobalRemove { name } => state.shared.change(|seen| {
                seen.outputs.remove(&name);
            }),
            _ => {}
        }
    }
}

impl Dispatch<WlOutput, u32> for State {
    fn event(
        state: &mut Self,
        _: &WlOutput,
        event: wl_output::Event,
        global: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            state.shared.change(|seen| {
                if let Some(output) = seen.outputs.get_mut(global) {
                    output.name = name;
                }
            });
        }
    }
}

impl Dispatch<ZxdgOutputV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgOutputV1,
        event: zxdg_output_v1::Event,
        global: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.shared.change(|seen| {
            let Some(output) = seen.outputs.get_mut(global) else {
                return;
            };
            match event {
                zxdg_output_v1::Event::LogicalPosition { x, y } => (output.x, output.y) = (x, y),
                zxdg_output_v1::Event::LogicalSize { width, height } => {
                    (output.width, output.height) = (width, height);
                }
                _ => {}
            }
        });
    }
}

impl Dispatch<ZkdeScreencastStreamUnstableV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &ZkdeScreencastStreamUnstableV1,
        event: zkde_screencast_stream_unstable_v1::Event,
        stream: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.shared.change(|seen| {
            if seen.stream != *stream {
                return;
            }
            match event {
                zkde_screencast_stream_unstable_v1::Event::Created { node } => {
                    seen.node = Some(node);
                }
                zkde_screencast_stream_unstable_v1::Event::Failed { error } => {
                    seen.failed = Some(error);
                }
                zkde_screencast_stream_unstable_v1::Event::Closed => seen.closed = true,
                _ => {}
            }
        });
    }
}

impl Dispatch<WlCallback, ()> for State {
    fn event(
        _: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: ignore ZxdgOutputManagerV1);
delegate_noop!(State: ignore ZkdeScreencastUnstableV1);
delegate_noop!(State: ignore OrgKdeKwinFakeInput);

/// A monitor that was made: its name on the desktop, and the stream that keeps it there.
struct Monitor {
    output: String,
    stream: ZkdeScreencastStreamUnstableV1,
}

/// The connection. Dropping it takes the monitor away.
pub struct Kwin {
    connection: Connection,
    qh: QueueHandle<State>,
    screencast: ZkdeScreencastUnstableV1,
    input: OrgKdeKwinFakeInput,
    shared: Arc<Shared>,
    monitor: Mutex<Option<Monitor>>,
    streams: AtomicU32,
}

impl Kwin {
    /// Connects to the compositor of this session. Blocks.
    pub fn connect() -> Result<Arc<Self>, String> {
        let failed = |e: &dyn std::fmt::Display| format!("KDE に接続できません（{e}）");
        let connection = Connection::connect_to_env().map_err(|e| failed(&e))?;
        let (globals, mut queue): (GlobalList, EventQueue<State>) =
            registry_queue_init(&connection).map_err(|e| failed(&e))?;
        let qh = queue.handle();
        let shared = Arc::new(Shared::default());
        let mut state = State {
            shared: shared.clone(),
            positions: None,
        };
        state.positions = globals.bind(&qh, 1..=3, ()).ok();
        let screencast: ZkdeScreencastUnstableV1 = globals
            .bind(&qh, SCREENCAST_SINCE..=4, ())
            .map_err(|e| failed(&e))?;
        let input: OrgKdeKwinFakeInput = globals
            .bind(&qh, FAKE_INPUT_SINCE..=4, ())
            .map_err(|e| failed(&e))?;
        input.authenticate("Pinohub".to_string(), "拡張画面".to_string());
        let outputs: Vec<(u32, u32)> = globals.contents().with_list(|list| {
            list.iter()
                .filter(|g| g.interface == WlOutput::interface().name)
                .map(|g| (g.name, g.version))
                .collect()
        });
        for (name, version) in outputs {
            state.add_output(globals.registry(), name, version, &qh);
        }
        queue.roundtrip(&mut state).map_err(|e| failed(&e))?;
        std::thread::Builder::new()
            .name("pinohub-kwin".into())
            .spawn(move || {
                while !state.shared.stop.load(Ordering::SeqCst) {
                    if queue.blocking_dispatch(&mut state).is_err() {
                        state.shared.change(|seen| seen.lost = true);
                        break;
                    }
                }
            })
            .map_err(|e| failed(&e))?;
        Ok(Arc::new(Self {
            connection,
            qh,
            screencast,
            input,
            shared,
            monitor: Mutex::new(None),
            streams: AtomicU32::new(0),
        }))
    }

    fn monitor(&self) -> MutexGuard<'_, Option<Monitor>> {
        self.monitor.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn flush(&self) {
        let _ = self.connection.flush();
    }

    /// Makes a monitor of `width` x `height` pixels (the one of before goes first). Blocks.
    pub fn make(
        &self,
        name: &str,
        description: &str,
        width: u32,
        height: u32,
    ) -> Result<(), String> {
        self.close();
        let id = self.streams.fetch_add(1, Ordering::SeqCst) + 1;
        self.shared.change(|seen| {
            seen.stream = id;
            seen.node = None;
            seen.failed = None;
            seen.closed = false;
        });
        let (name_owned, width, height) = (name.to_string(), width as i32, height as i32);
        let stream = if self.screencast.version() >= 4 {
            self.screencast.stream_virtual_output_with_description(
                name_owned,
                description.to_string(),
                width,
                height,
                1.0,
                POINTER_EMBEDDED,
                &self.qh,
                id,
            )
        } else {
            self.screencast.stream_virtual_output(
                name_owned,
                width,
                height,
                1.0,
                POINTER_EMBEDDED,
                &self.qh,
                id,
            )
        };
        self.flush();
        let output = format!("{OUTPUT_PREFIX}{name}");
        *self.monitor() = Some(Monitor {
            output: output.clone(),
            stream,
        });
        let made = self.shared.wait(MAKE, |seen| {
            if let Some(why) = &seen.failed {
                return Some(Err(why.clone()));
            }
            if seen.closed || seen.lost {
                return Some(Err("closed".to_string()));
            }
            let there = seen
                .outputs
                .values()
                .any(|o| o.name == output && o.width > 0 && o.height > 0);
            (seen.node.is_some() && there).then_some(Ok(()))
        });
        match made {
            Some(Ok(())) => Ok(()),
            Some(Err(why)) => {
                self.close();
                Err(format!("仮想モニターを作成できません（{why}）"))
            }
            None => {
                self.close();
                Err("仮想モニターを作成できません（応答がありません）".to_string())
            }
        }
    }

    /// Takes the monitor away.
    pub fn close(&self) {
        let Some(monitor) = self.monitor().take() else {
            return;
        };
        monitor.stream.close();
        self.flush();
        self.shared.wait(GONE, |seen| {
            (seen.lost || !seen.outputs.values().any(|o| o.name == monitor.output)).then_some(())
        });
    }

    /// The PipeWire node of the monitor's picture, while the monitor is there.
    pub fn node(&self) -> Option<u32> {
        self.monitor().as_ref()?;
        let seen = self.shared.seen();
        (!seen.closed && !seen.lost).then_some(seen.node).flatten()
    }

    /// The name of the monitor on the desktop.
    pub fn output(&self) -> Option<String> {
        self.monitor().as_ref().map(|m| m.output.clone())
    }

    /// Where the monitor is on the desktop now: left, top, width, height (the user can move and scale it).
    pub fn geometry(&self) -> Option<(f64, f64, f64, f64)> {
        let name = self.output()?;
        let seen = self.shared.seen();
        let o = seen.outputs.values().find(|o| o.name == name)?;
        Some((
            f64::from(o.x),
            f64::from(o.y),
            f64::from(o.width),
            f64::from(o.height),
        ))
    }

    pub fn touch_down(&self, id: u32, x: f64, y: f64) {
        self.input.touch_down(id, x, y);
    }

    pub fn touch_motion(&self, id: u32, x: f64, y: f64) {
        self.input.touch_motion(id, x, y);
    }

    pub fn touch_up(&self, id: u32) {
        self.input.touch_up(id);
    }

    pub fn touch_cancel(&self) {
        self.input.touch_cancel();
    }

    /// The touches told since the frame before are one frame.
    pub fn touch_frame(&self) {
        self.input.touch_frame();
        self.flush();
    }
}

impl Drop for Kwin {
    fn drop(&mut self) {
        self.close();
        self.shared.stop.store(true, Ordering::SeqCst);
        // An answer to come, for the thread that waits for events to see that it is over
        self.connection.display().sync(&self.qh, ());
        self.flush();
    }
}
