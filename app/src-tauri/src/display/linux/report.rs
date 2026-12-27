//! The diagnostic report's part about the extra screen that is Linux's (`diagnose`): why it cannot be used here, or
//! what it uses.

use super::video;
use std::fmt::Write;

/// The elements of GStreamer that a use can take.
const ELEMENTS: [&str; 9] = [
    "pipewiresrc",
    "appsrc",
    "videoconvert",
    "vapostproc",
    "vah264enc",
    "vah264lpenc",
    "nvh264enc",
    "openh264enc",
    "x264enc",
];

pub(in crate::display) fn report(out: &mut String) {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| "-".to_string());
    let _ = writeln!(
        out,
        "desktop: {} {} (KDE {})",
        var("XDG_CURRENT_DESKTOP"),
        var("XDG_SESSION_TYPE"),
        var("KDE_SESSION_VERSION")
    );
    let _ = writeln!(
        out,
        "usable here: {}",
        if super::supported() {
            "yes"
        } else {
            "no (KDE Plasma 6 on Wayland, with KWin's screencast and fake input)"
        }
    );
    out.push_str("GPU:\n");
    for card in gpus(std::path::Path::new("/sys/class/drm")) {
        let _ = writeln!(out, "  {card}");
    }
    match video::init() {
        Ok(()) => {
            let _ = writeln!(out, "{}", gstreamer::version_string());
            for element in ELEMENTS {
                let _ = writeln!(
                    out,
                    "  {element}: {}",
                    if video::has(element) { "yes" } else { "no" }
                );
            }
        }
        Err(why) => {
            let _ = writeln!(out, "{why}");
        }
    }
    let _ = writeln!(
        out,
        "pen: {}",
        if super::pen_allowed() {
            "allowed"
        } else {
            "not allowed"
        }
    );
}

/// The GPUs that `root` lists, as sysfs does: the card's name, its driver and its PCI ID.
fn gpus(root: &std::path::Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut found: Vec<String> = entries
        .filter_map(|entry| {
            let name = entry.ok()?.file_name().into_string().ok()?;
            // `card0`; `card0-DP-1` is a connector
            name.strip_prefix("card")?.parse::<u32>().ok()?;
            let uevent = std::fs::read_to_string(root.join(&name).join("device/uevent")).ok()?;
            let value = |key: &str| {
                uevent
                    .lines()
                    .find_map(|line| line.strip_prefix(key))
                    .unwrap_or("-")
            };
            Some(format!("{name}: {} {}", value("DRIVER="), value("PCI_ID=")))
        })
        .collect();
    found.sort();
    found
}
