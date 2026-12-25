//! The first-run setup on a PC (Android keeps its own flag in the Kotlin plugin). It is over once it was
//! finished, or when the server was set before this version had a setup (`data/store.rs`).

use crate::data::store;

#[tauri::command]
pub fn pc_onboarded() -> bool {
    store::onboarded()
}

#[tauri::command]
pub fn set_pc_onboarded(value: bool) -> Result<(), String> {
    store::set_onboarded(value)
}
