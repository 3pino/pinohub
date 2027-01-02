//! What the capture asks KDE Plasma.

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
