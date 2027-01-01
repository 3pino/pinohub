//! PC only: Android keeps its own flag in the Kotlin plugin.

use crate::data::store;

#[tauri::command]
pub fn pc_onboarded() -> bool {
    store::onboarded()
}

#[tauri::command]
pub fn set_pc_onboarded(value: bool) -> Result<(), String> {
    store::set_onboarded(value)
}
