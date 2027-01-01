//! See development/data.md.
//!
//! `config.json` is split into new files, made first in a folder among the secrets. `app_paths::migrate` then places
//! them together with the tailnet's state, and records it once all are in place: either all are in use, or none. The move
//! leaves the old files as they are; a later start removes them (`cleanup.rs`).

use super::{store, Layout, Roots};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use tauri_kit::app_paths::{
    self,
    fs::FileLock,
    migrate::{ActiveSide, ItemOutcome, MigrateItem},
    old, AppPaths,
};

/// Recorded in `local/migration-state.json` once everything is placed. Never change it.
pub(super) const SETTINGS_ID: &str = "settings";
const STAGING: &str = ".moving-";

/// Also returns whether nothing of the old folders is left to take over.
pub(super) fn run(roots: Roots) -> (Layout, bool) {
    let app = match unified(&roots) {
        Ok(app) => app,
        Err(why) => return (Layout::in_old(roots, why), false),
    };
    let moved = match app_paths::migrate::active_side(&app, SETTINGS_ID) {
        Ok(ActiveSide::New) => Ok(()),
        Ok(ActiveSide::Legacy) => move_in(&roots, &app),
        // A record that cannot be read: once the new settings are there, the old data is not taken up again
        Err(e) if app.settings_jsonc().is_file() => {
            crate::diag::warn(
                "data",
                &format!("the record of the move cannot be read ({e})"),
            );
            Ok(())
        }
        Err(e) => Err(format!("the record of the move cannot be read: {e}")),
    };
    match moved {
        Ok(()) => {
            let taken_over = old::retired(&app) || take_over_tailnet(&roots, &app);
            let layout = Layout::in_unified(roots, app);
            store::at_start(&layout);
            (layout, taken_over)
        }
        Err(why) => {
            crate::diag::warn(
                "data",
                &format!("the old folders stay in use for this run: {why}"),
            );
            (Layout::in_old(roots, why), false)
        }
    }
}

/// Writes nothing.
pub(super) fn look(roots: Roots) -> Layout {
    let app = match unified(&roots) {
        Ok(app) => app,
        Err(why) => return Layout::in_old(roots, why),
    };
    let moved = match app_paths::migrate::active_side(&app, SETTINGS_ID) {
        Ok(ActiveSide::New) => true,
        Ok(ActiveSide::Legacy) => {
            !roots.config.join("config.json").exists() && !roots.config.join("tunnel").exists()
        }
        Err(_) => app.settings_jsonc().is_file(),
    };
    if moved {
        Layout::in_unified(roots, app)
    } else {
        Layout::in_old(roots, "not moved yet")
    }
}

fn unified(roots: &Roots) -> Result<AppPaths, String> {
    let root = roots.unified.clone().ok_or("no unified folder")?;
    AppPaths::from_root(root).map_err(|e| e.to_string())
}

fn move_in(roots: &Roots, app: &AppPaths) -> Result<(), String> {
    let secrets = app.secrets_dir();
    let cannot = |dir: &Path, e: std::io::Error| format!("cannot make {}: {e}", dir.display());
    app_paths::fs::ensure_dir(app.root()).map_err(|e| cannot(app.root(), e))?;
    app_paths::fs::ensure_secret_dir(&secrets).map_err(|e| cannot(&secrets, e))?;
    // Held while the files wait: another pinohub must not remove them, or they would be recorded as moved though
    // nothing was placed. (`migrate_files` has its own lock.)
    let _lock = FileLock::acquire(&app.local_dir().join("move.lock")).map_err(|e| e.to_string())?;
    if app_paths::migrate::active_side(app, SETTINGS_ID).map_err(|e| e.to_string())?
        == ActiveSide::New
    {
        return Ok(());
    }
    let tunnel = roots.config.join("tunnel");
    // The old core writes the tailnet's state while it runs
    crate::tunnel::stop_left_core(&tunnel.join("core.pid"))?;
    let config = roots.config.join("config.json");
    reachable(&config)?;
    let old = store::read_object(&config)?;

    remove_staging(&secrets);
    let staging = secrets.join(format!("{STAGING}{}", std::process::id()));
    let placed = stage(old.as_ref(), &tunnel.join("tailscale"), app, &staging)
        .and_then(|items| place(app, &items));
    remove_staging(&secrets);
    placed
}

/// An older version run after the move keeps the node's state in the old folder. When it signed in there again, that
/// state is the newer one and is taken over; one without a sign-in (as on Android) replaces nothing. Before the core
/// starts. False: it could not be.
fn take_over_tailnet(roots: &Roots, app: &AppPaths) -> bool {
    let tunnel = roots.config.join("tunnel");
    let old = tunnel.join("tailscale");
    let bytes = match std::fs::read(old.join(store::TAILNET)) {
        Ok(bytes) => bytes,
        Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
    };
    let now = store::digest(&bytes);
    let signed_in = serde_json::from_slice(&bytes).is_ok_and(|state| store::holds_sign_in(&state));
    match store::seen(app, store::TAILNET) {
        Some(before) if before == now => return true,
        Some(_) if !signed_in => return true,
        Some(_) => {
            if let Err(e) = copy_state(&tunnel, app) {
                crate::diag::warn(
                    "data",
                    &format!("the old tailnet state is not taken over ({e})"),
                );
                return false;
            }
        }
        // What was there before is not known: the state in use stays
        None => {}
    }
    store::set_seen(app, store::TAILNET, now);
    true
}

fn tailnet_digest(dir: &Path) -> Option<String> {
    let bytes = std::fs::read(dir.join("tailscaled.state")).ok()?;
    Some(store::digest(&bytes))
}

fn copy_state(tunnel: &Path, app: &AppPaths) -> Result<(), String> {
    // Neither core may write the state while it is copied
    crate::tunnel::stop_left_core(&tunnel.join("core.pid"))?;
    crate::tunnel::stop_left_core(&app.local_dir().join("core.pid"))?;
    let old = tunnel.join("tailscale");
    let new = app.secrets_dir().join(store::TAILSCALE_STATE);
    for relative in files_under(&old)? {
        let from = old.join(&relative);
        let to = new.join(&relative);
        let bytes =
            std::fs::read(&from).map_err(|e| format!("cannot read {}: {e}", from.display()))?;
        app_paths::fs::atomic_write_secret(&to, &bytes)
            .map_err(|e| format!("cannot write {}: {e}", to.display()))?;
    }
    Ok(())
}

/// A link to nothing (a disk that is not mounted) is not the same as no file: nothing is moved then.
fn reachable(path: &Path) -> Result<(), String> {
    let broken = path.ancestors().find(|p| p.is_symlink() && !p.exists());
    match broken {
        Some(link) => Err(format!("{} is a link to nothing", link.display())),
        None => Ok(()),
    }
}

fn remove_staging(secrets: &Path) {
    let Ok(entries) = std::fs::read_dir(secrets) else {
        return;
    };
    for entry in entries.flatten() {
        if entry.file_name().to_string_lossy().starts_with(STAGING) {
            if let Err(e) = std::fs::remove_dir_all(entry.path()) {
                eprintln!("pinohub: cannot remove {} ({e})", entry.path().display());
            }
        }
    }
}

/// In the order they are placed. The settings come last: the other apps read the unified settings as soon as they are
/// there.
fn stage(
    old: Option<&Map<String, Value>>,
    tailscale: &Path,
    app: &AppPaths,
    staging: &Path,
) -> Result<Vec<MigrateItem>, String> {
    // Without a body the file is not made: nothing is placed, and a file there already stays.
    let made = |name: &str, body: Option<Vec<u8>>| -> Result<PathBuf, String> {
        let path = staging.join(name);
        if let Some(body) = body {
            app_paths::fs::atomic_write_secret(&path, &body)
                .map_err(|e| format!("cannot write {name}: {e}"))?;
        }
        Ok(path)
    };
    let mut items = vec![MigrateItem::secret(
        "tunnel-auth",
        [made(
            "tunnel-auth.json",
            old.and_then(store::auth_from_old),
        )?],
        store::auth_path(app),
    )];
    let state = app.secrets_dir().join(store::TAILSCALE_STATE);
    for relative in files_under(tailscale)? {
        let id: Vec<_> = relative
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect();
        items.push(MigrateItem::secret(
            format!("tailscale/{}", id.join("/")),
            [tailscale.join(&relative)],
            state.join(&relative),
        ));
    }
    items.push(MigrateItem::new(
        "device",
        [made("device.json", old.and_then(store::device_from_old))?],
        app.device_json(),
    ));
    let tailnet = tailnet_digest(tailscale).unwrap_or_default();
    items.push(MigrateItem::new(
        "state",
        [made(
            "state.json",
            Some(store::state_from_old(old, tailnet)),
        )?],
        app.state_json(),
    ));
    items.push(MigrateItem::new(
        SETTINGS_ID,
        [made("settings.jsonc", old.map(store::settings_from_old))?],
        app.settings_jsonc(),
    ));
    Ok(items)
}

/// Relative to `dir`. The logs are left out: they are made again.
fn files_under(dir: &Path) -> Result<Vec<PathBuf>, String> {
    reachable(dir)?;
    let mut found = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        let path = dir.join(&folder);
        let cannot = |e: std::io::Error| format!("cannot list {}: {e}", path.display());
        let entries = match std::fs::read_dir(&path) {
            Ok(entries) => entries,
            // Never signed in
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && folder.as_os_str().is_empty() => {
                break
            }
            Err(e) => return Err(cannot(e)),
        };
        for entry in entries {
            let entry = entry.map_err(cannot)?;
            let kind = entry.file_type().map_err(cannot)?;
            let name = entry.file_name();
            let relative = folder.join(&name);
            if kind.is_dir() {
                folders.push(relative);
                continue;
            }
            let file = kind.is_file() || (kind.is_symlink() && entry.path().is_file());
            let name = name.to_string_lossy();
            let log = name.starts_with("tailscaled.log") && name.ends_with(".txt");
            if file && !log {
                found.push(relative);
            }
        }
    }
    found.sort();
    Ok(found)
}

fn place(app: &AppPaths, items: &[MigrateItem]) -> Result<(), String> {
    let report = app_paths::migrate::migrate_files(app, items).map_err(|e| e.to_string())?;
    let mut failed = Vec::new();
    for item in &report.items {
        match &item.outcome {
            ItemOutcome::Copied {
                backed_up_to: Some(kept),
            } => eprintln!(
                "pinohub: the file that was there is kept as {}",
                kept.display()
            ),
            ItemOutcome::Failed { message } => failed.push(format!("{}: {message}", item.id)),
            _ => {}
        }
    }
    if report.completed {
        Ok(())
    } else {
        Err(failed.join("; "))
    }
}
