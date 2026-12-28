//! The Hz of the virtual monitor. KWin makes a virtual output at 60 Hz; another rate is a custom mode of the output,
//! set with `kscreen-doctor` (Plasma's libkscreen). KWin keeps an output's modes by its name, over the uses.

use super::super::options::PLAIN;
use serde_json::Value;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const DOCTOR: &str = "kscreen-doctor";
/// How long it may take.
const LIMIT: Duration = Duration::from_secs(10);

/// Sets the monitor `output`, of `width` by `height`, to `hz`; the Hz it has then.
pub(super) fn set(output: &str, width: u32, height: u32, hz: u32) -> u32 {
    let set = try_set(output, (width, height), hz);
    if let Err(why) = &set {
        crate::display::log::line(&format!("the monitor does not take {hz} Hz: {why}"));
    }
    // Where nothing says what it has, it has the one KWin made it with
    set.or_else(|_| read(output).map(|seen| seen.current_hz()))
        .ok()
        .filter(|hz| *hz > 0)
        .unwrap_or(PLAIN)
}

fn try_set(output: &str, size: (u32, u32), hz: u32) -> Result<u32, String> {
    let mut seen = read(output)?;
    if seen.current_hz() == hz {
        return Ok(hz);
    }
    let id = match seen.mode(size, hz) {
        Some(mode) => mode.id.clone(),
        None => {
            // In mHz, with the full blanking
            doctor(&[&format!(
                "output.{output}.addCustomMode.{}.{}.{}.full",
                size.0,
                size.1,
                hz * 1000
            )])?;
            seen = read(output)?;
            let added = seen.mode(size, hz).ok_or("the mode was not added")?;
            added.id.clone()
        }
    };
    doctor(&[&format!("output.{output}.mode.{id}")])?;
    let now = read(output)?.current_hz();
    if now == hz {
        Ok(now)
    } else {
        Err(format!("it stays at {now} Hz"))
    }
}

#[derive(Debug)]
struct Mode {
    id: String,
    size: (u32, u32),
    hz: u32,
}

#[derive(Debug)]
struct Seen {
    current: String,
    modes: Vec<Mode>,
}

impl Seen {
    fn current_hz(&self) -> u32 {
        let current = self.modes.iter().find(|m| m.id == self.current);
        current.map_or(0, |m| m.hz)
    }

    fn mode(&self, size: (u32, u32), hz: u32) -> Option<&Mode> {
        self.modes.iter().find(|m| m.size == size && m.hz == hz)
    }
}

/// What `kscreen-doctor -j` says of `output`.
fn parse(said: &str, output: &str) -> Option<Seen> {
    let said: Value = serde_json::from_str(said).ok()?;
    let found = said["outputs"]
        .as_array()?
        .iter()
        .find(|o| o["name"] == output)?;
    let modes = found["modes"].as_array()?.iter().filter_map(|mode| {
        let side = |name: &str| u32::try_from(mode["size"][name].as_u64()?).ok();
        Some(Mode {
            id: mode["id"].as_str()?.to_string(),
            size: (side("width")?, side("height")?),
            hz: mode["refreshRate"].as_f64()?.round() as u32,
        })
    });
    Some(Seen {
        current: found["currentModeId"].as_str()?.to_string(),
        modes: modes.collect(),
    })
}

fn read(output: &str) -> Result<Seen, String> {
    parse(&doctor(&["-j"])?, output).ok_or_else(|| format!("{DOCTOR} does not list {output}"))
}

/// Runs `kscreen-doctor`; what it said. Blocks.
fn doctor(args: &[&str]) -> Result<String, String> {
    let mut command = Command::new(DOCTOR);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child =
        tauri_kit::session_end::spawn(&mut command).map_err(|e| format!("{DOCTOR}: {e}"))?;
    let mut out = child.stdout.take();
    let said = std::thread::spawn(move || {
        let mut said = String::new();
        if let Some(out) = out.as_mut() {
            let _ = out.read_to_string(&mut said);
        }
        said
    });
    let until = Instant::now() + LIMIT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(said.join().unwrap_or_default()),
            Ok(Some(status)) => return Err(format!("{DOCTOR}: {status}")),
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{DOCTOR} does not answer"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAID: &str = r#"{"outputs": [
        {"name": "eDP-1", "currentModeId": "1",
         "modes": [{"id": "1", "refreshRate": 60, "size": {"width": 800, "height": 1280}}]},
        {"name": "Virtual-Pinohub-A1", "currentModeId": "2",
         "modes": [{"id": "2", "refreshRate": 60, "size": {"width": 800, "height": 1280}},
                   {"id": "3", "refreshRate": 119.98, "size": {"width": 800, "height": 1280}}]}
    ]}"#;

    #[test]
    fn reads_the_modes_of_the_monitor() {
        let seen = parse(SAID, "Virtual-Pinohub-A1").unwrap();
        assert_eq!(seen.current_hz(), 60);
        assert_eq!(seen.mode((800, 1280), 120).unwrap().id, "3");
        assert!(seen.mode((1280, 800), 120).is_none());
        assert!(parse(SAID, "Virtual-Pinohub-B2").is_none());
        assert!(parse("", "eDP-1").is_none());
    }
}
