//! The mouse and keyboard's capture (src/share/capture) in a KWin without a screen, with input made through
//! `org_kde_kwin_fake_input`. Run it with scripts/share-capture/run.sh, never against the session in use.
#![cfg(target_os = "linux")]

use std::io::{BufRead, BufReader, Write};
use std::os::fd::AsFd;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{
    wl_buffer, wl_compositor, wl_keyboard, wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, QueueHandle, WEnum};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;

const ESC: u32 = 1;
const A: u32 = 30;
const SHIFT: u32 = 42;
const META: u32 = 125;
const LEFT_BUTTON: u32 = 272;

/// The window of an app on this PC: how many key presses it got.
#[derive(Default)]
struct State {
    configured: bool,
    typed: u32,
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

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_keyboard::Event::Key {
            state: WEnum::Value(wl_keyboard::KeyState::Pressed),
            ..
        } = event
        {
            state.typed += 1;
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn event(
        _: &mut Self,
        base: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            base.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for State {
    fn event(
        state: &mut Self,
        surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            surface.ack_configure(serial);
            state.configured = true;
        }
    }
}

delegate_noop!(State: ignore OrgKdeKwinFakeInput);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore xdg_toplevel::XdgToplevel);

struct Input {
    input: OrgKdeKwinFakeInput,
    queue: EventQueue<State>,
    state: State,
}

impl Input {
    fn new() -> Input {
        let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
        assert_eq!(
            display, "wl-pinohub-share",
            "only in the compositor which run.sh makes"
        );
        let connection = Connection::connect_to_env().unwrap();
        let (globals, mut queue) = registry_queue_init::<State>(&connection).unwrap();
        let handle = queue.handle();
        let input: OrgKdeKwinFakeInput = globals.bind(&handle, 4..=4, ()).unwrap();
        input.authenticate("pinohub test".into(), "test".into());
        let mut state = State::default();

        // A window, which gets the keyboard as any app's does
        let compositor: wl_compositor::WlCompositor = globals.bind(&handle, 1..=4, ()).unwrap();
        let shm: wl_shm::WlShm = globals.bind(&handle, 1..=1, ()).unwrap();
        let base: xdg_wm_base::XdgWmBase = globals.bind(&handle, 1..=1, ()).unwrap();
        let seat: wl_seat::WlSeat = globals.bind(&handle, 1..=5, ()).unwrap();
        seat.get_keyboard(&handle, ());
        let surface = compositor.create_surface(&handle, ());
        base.get_xdg_surface(&surface, &handle, ())
            .get_toplevel(&handle, ());
        surface.commit();
        queue.roundtrip(&mut state).unwrap();
        assert!(state.configured, "the window was not configured");
        let pixels = tempfile::tempfile().unwrap();
        pixels.set_len(400 * 300 * 4).unwrap();
        let pool = shm.create_pool(pixels.as_fd(), 400 * 300 * 4, &handle, ());
        let buffer =
            pool.create_buffer(0, 400, 300, 400 * 4, wl_shm::Format::Xrgb8888, &handle, ());
        surface.attach(Some(&buffer), 0, 0);
        surface.commit();
        let mut window = Input {
            input,
            queue,
            state,
        };
        window.done();
        window
    }

    fn done(&mut self) {
        self.queue.roundtrip(&mut self.state).unwrap();
        std::thread::sleep(Duration::from_millis(100));
    }

    /// A key typed now goes to the window of this PC.
    fn typed_here(&mut self) -> bool {
        let before = self.state.typed;
        self.key(A, 1);
        self.key(A, 0);
        self.done();
        self.state.typed > before
    }

    /// Into the screen, then over its right edge.
    fn cross(&mut self) {
        self.input.pointer_motion_absolute(960.0, 540.0);
        self.done();
        self.input.pointer_motion(2000.0, 0.0);
        self.done();
    }

    fn key(&mut self, key: u32, state: u32) {
        self.input.keyboard_key(key, state);
        self.done();
    }
}

struct Capture {
    child: Child,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    /// The app says `alive` while this is set.
    beating: Arc<AtomicBool>,
    lines: mpsc::Receiver<String>,
}

impl Capture {
    fn start() -> Capture {
        let mut child = Command::new(env!("CARGO_BIN_EXE_pinohub-app"))
            .arg("--share-capture")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let (sender, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                println!("< {line}");
                if line != "alive" && sender.send(line).is_err() {
                    break;
                }
            }
        });
        let stdin = Arc::new(Mutex::new(Some(stdin)));
        let beating = Arc::new(AtomicBool::new(true));
        let (to, beat) = (stdin.clone(), beating.clone());
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(500));
            let mut to = to.lock().unwrap();
            let Some(stdin) = to.as_mut() else { break };
            if beat.load(Ordering::SeqCst) && writeln!(stdin, "alive").is_err() {
                break;
            }
        });
        Capture {
            child,
            stdin,
            beating,
            lines,
        }
    }

    fn command(&mut self, command: &str) {
        println!("> {command}");
        let mut stdin = self.stdin.lock().unwrap();
        writeln!(stdin.as_mut().unwrap(), "{command}").unwrap();
        drop(stdin);
        std::thread::sleep(Duration::from_millis(500));
    }

    /// The next line which starts so; motions on the way are passed over.
    fn expect(&self, start: &str) -> String {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            let line = self
                .lines
                .recv_timeout(end.saturating_duration_since(Instant::now()))
                .unwrap_or_else(|_| panic!("no line {start:?}"));
            if line.starts_with(start) {
                return line;
            }
            assert!(line.starts_with("move "), "{line:?} before {start:?}");
        }
    }

    fn nothing(&self) {
        std::thread::sleep(Duration::from_secs(1));
        while let Ok(line) = self.lines.try_recv() {
            assert!(line.starts_with("move "), "{line:?}");
        }
    }
}

fn set_layout(index: u32) {
    let status = Command::new("dbus-send")
        .args([
            "--session",
            "--print-reply",
            "--dest=org.kde.keyboard",
            "/Layouts",
            "org.kde.KeyboardLayouts.setLayout",
            &format!("uint32:{index}"),
        ])
        .status()
        .unwrap();
    assert!(status.success());
    std::thread::sleep(Duration::from_millis(500));
}

#[test]
#[ignore = "needs the KWin of scripts/share-capture/run.sh"]
fn the_input_is_taken_at_the_edge_and_given_back() {
    let mut input = Input::new();
    let mut capture = Capture::start();
    capture.expect("ready");

    capture.command("sides right");
    assert!(input.typed_here());
    input.cross();
    capture.expect("enter right");
    capture.expect("layout jis");

    // What is typed and clicked goes out
    input.input.button(LEFT_BUTTON, 1);
    input.input.button(LEFT_BUTTON, 0);
    input.done();
    capture.expect("btn 272 1");
    capture.expect("btn 272 0");
    assert!(!input.typed_here());
    capture.expect("key 30 1");
    capture.expect("key 30 0");

    // Meta+Shift+Esc gives the input back
    input.key(META, 1);
    input.key(SHIFT, 1);
    input.key(ESC, 1);
    capture.expect("key 125 1");
    capture.expect("key 42 1");
    capture.expect("leave");
    input.key(ESC, 0);
    input.key(SHIFT, 0);
    input.key(META, 0);
    capture.nothing();
    assert!(input.typed_here(), "the keyboard did not come back");

    // The layout in use is told at each crossing
    set_layout(1);
    input.cross();
    capture.expect("enter right");
    capture.expect("layout us");
    capture.command("release");
    input.input.pointer_motion_absolute(960.0, 540.0);
    input.done();
    assert!(input.typed_here(), "the keyboard did not come back");
    capture.nothing();

    // Meta and Shift which were held before the edge count too
    input.key(META, 1);
    input.key(SHIFT, 1);
    input.cross();
    capture.expect("enter right");
    capture.expect("layout us");
    input.key(ESC, 1);
    capture.expect("leave");
    input.key(ESC, 0);
    input.key(SHIFT, 0);
    input.key(META, 0);
    capture.nothing();

    // The input stays over there while the app says it is at work, and comes back when it stops
    input.cross();
    capture.expect("enter right");
    capture.expect("layout us");
    std::thread::sleep(Duration::from_secs(4));
    capture.nothing();
    capture.beating.store(false, Ordering::SeqCst);
    capture.expect("leave");
    capture.beating.store(true, Ordering::SeqCst);
    input.done();
    assert!(input.typed_here(), "the keyboard did not come back");

    // An edge which leads nowhere does nothing
    capture.command("sides ");
    input.cross();
    capture.nothing();

    // An edge which opens under a pointer resting there takes nothing; leaving and crossing it does. A few times:
    // the look for the pointer counts on the compositor's order
    for _ in 0..3 {
        capture.command("sides ");
        input.cross();
        capture.command("sides right");
        capture.nothing();
        assert!(input.typed_here(), "the keyboard did not come back");
        input.cross();
        capture.expect("enter right");
        capture.expect("layout us");
        capture.command("release");
    }

    // Without its stdin it ends
    capture.stdin.lock().unwrap().take();
    let end = Instant::now() + Duration::from_secs(5);
    while capture.child.try_wait().unwrap().is_none() {
        assert!(Instant::now() < end, "the capture did not end");
        std::thread::sleep(Duration::from_millis(100));
    }
}
