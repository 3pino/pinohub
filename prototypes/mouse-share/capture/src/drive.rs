//! Makes input in a KWin made for the test (`mouse-share-proto drive`), through `org_kde_kwin_fake_input`. It only
//! reaches the compositor of WAYLAND_DISPLAY. Never run it against the session in use.
//!
//! Lines on stdin: `m <dx> <dy>`, `a <x> <y>` (absolute), `b <evdev button> <0|1>`, `k <evdev key> <0|1>`, `s <ms>`.

use std::error::Error;
use std::io::BufRead;
use std::time::Duration;

use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::wl_registry;
use wayland_client::{delegate_noop, Connection, Dispatch, QueueHandle};
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;

struct State;

pub fn run() -> Result<(), Box<dyn Error>> {
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    if !display.starts_with("wl-probe") {
        return Err(format!("only a compositor made for the test (wl-probe*), not {display:?}").into());
    }
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
    let input: OrgKdeKwinFakeInput = globals.bind(&queue.handle(), 4..=4, ())?;
    input.authenticate("mouse-share-proto".into(), "test".into());
    queue.roundtrip(&mut State)?;
    println!("ready");

    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let word: Vec<&str> = line.split_whitespace().collect();
        match word.as_slice() {
            ["m", x, y] => input.pointer_motion(x.parse()?, y.parse()?),
            ["a", x, y] => input.pointer_motion_absolute(x.parse()?, y.parse()?),
            ["b", button, state] => input.button(button.parse()?, state.parse()?),
            ["k", key, state] => input.keyboard_key(key.parse()?, state.parse()?),
            ["s", ms] => std::thread::sleep(Duration::from_millis(ms.parse()?)),
            ["q"] => break,
            _ => {
                println!("unknown {line}");
                continue;
            }
        }
        queue.roundtrip(&mut State)?;
        println!("ok {line}");
    }
    Ok(())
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

delegate_noop!(State: ignore OrgKdeKwinFakeInput);
