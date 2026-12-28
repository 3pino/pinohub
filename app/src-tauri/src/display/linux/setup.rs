//! What the screen needs of this PC that the app's package only recommends: GStreamer's plugins (the capture and
//! the encoders). What is missing when a use starts is installed with the administrator's password (an update from
//! the app does not install what a package recommends).

use super::video;
use std::process::Command;

/// The elements a use cannot do without, and the package that has each.
const NEEDED: [(&str, &str); 3] = [
    ("pipewiresrc", "gstreamer1.0-pipewire"),
    ("appsrc", "gstreamer1.0-plugins-base"),
    ("videoconvert", "gstreamer1.0-plugins-base"),
];

/// Installs what the screen needs (`linux/install-display`, which the package puts there).
const INSTALL: &str = "/usr/lib/pinohub/install-display";

/// Runs a program of the package as the administrator: the desktop asks for the password, and says what for
/// (`linux/dev.pinohub.app.policy`). Blocks.
pub(super) fn elevated(program: &str) -> Result<(), String> {
    let out = tauri_kit::session_end::output(Command::new("pkexec").arg(program))
        .map_err(|e| format!("pkexec を実行できません（{e}）"))?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(126) => Err("管理者権限の認証が取り消されました".into()),
        Some(127) => Err("管理者権限の認証に失敗しました".into()),
        _ => {
            let said = String::from_utf8_lossy(&out.stderr);
            crate::display::log::line(&format!("{program} failed: {said}"));
            Err(said
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("失敗しました")
                .chars()
                .take(240)
                .collect())
        }
    }
}

/// The package of an element that is not there.
fn missing() -> Option<&'static str> {
    NEEDED
        .iter()
        .find(|(element, _)| !video::has(element))
        .map(|(_, package)| *package)
}

/// Installs what the screen needs. Blocks.
fn install() -> Result<(), String> {
    crate::display::log::line("installing what the screen needs");
    elevated(INSTALL)?;
    gstreamer::Registry::update().map_err(|e| e.to_string())
}

/// An encoder that works on this PC, with everything else the capture needs; installs what is missing. Blocks.
/// `installing` is called before something is installed.
pub(super) fn prepare(installing: impl Fn()) -> Result<video::Encoder, String> {
    video::init()?;
    let found = missing().is_none().then(video::pick).flatten();
    // The CPU's encoder is taken only when the GPU's plugin is there and this GPU gives nothing by it
    if let Some(encoder) = found.filter(|e| e.hardware() || video::has_plugin("va")) {
        return Ok(encoder);
    }
    installing();
    if let Err(why) = install() {
        // The CPU encodes when the user does not want the GPU's plugin
        return found.ok_or(why);
    }
    if let Some(package) = missing() {
        return Err(format!("必要なソフトがありません（{package}）"));
    }
    video::pick().ok_or_else(|| "この PC では映像を作れません".to_string())
}
