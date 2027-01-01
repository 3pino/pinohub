//! Removes what the versions before left in their places (development/data.md, "古い場所の削除"). The conditions which
//! hold for every file are `app_paths::old`'s; this names the files and judges what replaced them.

use super::{store, Layout, Roots, IDENTIFIER, OVERRIDE_ENV};
use std::ffi::OsString;
use std::path::Path;
use tauri_kit::app_paths::{
    old::{self, Earlier, Item, Places, Refused},
    AppPaths,
};

/// For the start, once the old node's state is taken over: nothing is taken over from the old places afterwards.
pub(super) fn run(layout: &Layout, earlier: Earlier) {
    let (Some(home), Some(config)) = (dirs::home_dir(), dirs::config_dir()) else {
        return;
    };
    let window = config.join(IDENTIFIER);
    remove(layout, earlier, &window, &home, &old::process_env);
}

/// `window`: the folder of the window's old place.
pub(super) fn remove(
    layout: &Layout,
    earlier: Earlier,
    window: &Path,
    home: &Path,
    env: &dyn Fn(&str) -> Option<OsString>,
) {
    let Some(app) = layout.unified() else {
        return;
    };
    let places = Places {
        app,
        earlier,
        home,
        overrides: &[OVERRIDE_ENV],
        env,
    };
    match old::remove(&places, &items(&layout.roots, window, app)) {
        // Without a removal nothing is said: on Windows the install folder is left at every start
        Ok(done) if done.removed > 0 || !done.failed.is_empty() => crate::diag::info(
            "data",
            &format!(
                "old folders: {} removed, {} left, failed: {:?}",
                done.removed, done.left, done.failed
            ),
        ),
        Ok(_) | Err(Refused::NotMoved) => {}
        Err(why) => crate::diag::info("data", &format!("the old folders are left: {why:?}")),
    }
}

/// In the order they go: a folder's own entry after what is in it.
fn items(roots: &Roots, window: &Path, app: &AppPaths) -> Vec<Item> {
    let Roots {
        config,
        cache,
        local_data,
        ..
    } = roots;
    let tunnel = config.join("tunnel");
    let display = local_data.join("display");
    // A core which a version before left behind writes the node's state
    let stopped = crate::tunnel::stop_left_core(&tunnel.join("core.pid")).is_ok();
    let settings = carried(&config.join("config.json"), app);
    let node = stopped
        && sign_in_kept(
            &tunnel.join("tailscale"),
            &app.secrets_dir().join(store::TAILSCALE_STATE),
        );

    let mut items = vec![
        Item::file(config, config.join("config.json"), settings),
        // Of a version before which ended while it saved
        Item::file(config, config.join("config.json.tmp"), settings),
        Item::file(config, tunnel.join("config.json"), settings),
        Item::folder(config, tunnel.join("tailscale"), node),
        Item::file(config, tunnel.join("core.pid"), stopped),
    ];
    for name in ["core.log", "core.prev.log", "core.stderr.log"] {
        items.push(Item::file(config, tunnel.join(name), true));
    }
    items.extend([
        // Files which were received are the user's
        Item::empty_folder(config, tunnel.join("Taildrop")),
        Item::empty_folder(config, &tunnel),
        Item::folder(config, config.join("logs"), true),
        Item::empty_folder(config, config),
        Item::folder(cache, cache.join("downloads"), true),
    ]);
    for name in ["adb", "ffmpeg", "adb.new", "ffmpeg.new"] {
        items.push(Item::folder(local_data, display.join(name), true));
    }
    for name in [
        "adb.zip",
        "ffmpeg.zip",
        "display.log",
        "display.prev.log",
        "display-measure.log",
        "last-error.txt",
    ] {
        items.push(Item::file(local_data, display.join(name), true));
    }
    items.extend([
        Item::empty_folder(local_data, &display),
        // On Windows these two are one folder, and the one the app is installed in
        Item::empty_folder(local_data, local_data),
        Item::empty_folder(cache, cache),
        // The folder stays: the window-state plugin makes it again at every end of the app
        Item::file(window, window.join(".window-state.json"), true),
    ]);
    items
}

/// Whether what the old `config.json` holds is in the new files. True also once it is gone.
fn carried(old: &Path, app: &AppPaths) -> bool {
    let Ok(old) = store::read_object(old) else {
        return false;
    };
    if !store::settings_readable(app) {
        return false;
    }
    let Some(old) = old else {
        return true;
    };
    (store::auth_from_old(&old).is_none() || key_not_needed_from_old(app))
        && (!store::has_device_id(&old) || store::device_has_id(app))
}

/// The new side holds an auth key, or needs none: with the node signed in, a key which was cleared is not wanted
/// back. Not while the key's file cannot be read.
fn key_not_needed_from_old(app: &AppPaths) -> bool {
    store::read_object(&store::auth_path(app)).is_ok()
        && (!store::auth_key(app).is_empty()
            || signed_in(&app.secrets_dir().join(store::TAILSCALE_STATE)) == Some(true))
}

/// The old node state holds no sign-in, or the one in use holds one too. False also when one cannot be read.
fn sign_in_kept(old: &Path, new: &Path) -> bool {
    match signed_in(old) {
        Some(false) => true,
        Some(true) => signed_in(new) == Some(true),
        None => false,
    }
}

/// Whether the node state of the folder `state` holds a sign-in. None: it cannot be read.
fn signed_in(state: &Path) -> Option<bool> {
    let found = store::read_object(&state.join(store::TAILNET)).ok()?;
    Some(found.is_some_and(|map| store::holds_sign_in(&map)))
}
