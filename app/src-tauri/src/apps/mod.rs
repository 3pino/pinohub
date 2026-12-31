//! Installing and updating the 3pino Works apps on a PC (Linux and Windows). The Android side is the
//! Kotlin plugin (installer/, through Shizuku); the screen calls the same commands on both:
//! `catalog`, `set_beta`, `install_app`, `install_status`, `open_catalog_app` (and `install_apps`
//! for a batch on a PC, which installs Linux `.deb` packages in one `pkexec dpkg -i` call).
//!
//! The steps of an install: the latest version (`release`) -> the file and its `.sig` from GitHub ->
//! the signature against the key pinned in the catalog (`signature`) -> the OS's way to install
//! (`linux`, `windows`) -> the app's own step, if it has one (`after_install`). A file with a wrong
//! signature is never installed. Downloads run in parallel across apps; only the OS install step waits
//! its turn so package managers and prompts do not collide.
//!
//! An app that is running quits and is opened again around it (`running`), after the user's confirmation
//! when that interrupts work (`update_work`, `confirm`).

mod after_install;
mod catalog;
mod confirm;
#[cfg(target_os = "linux")]
mod linux;
mod parse;
mod release;
mod running;
mod signature;
pub mod versions;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(windows)]
use windows as platform;

use crate::data::store;
use after_install::Notice;
use catalog::Entry;
use confirm::{Asker, ConfirmRequest};
use running::{AppWork, Confirmed, Proc};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tauri::{ipc::Channel, AppHandle, Emitter, Manager};
use tauri_plugin_update_restart::{client, Status, UpdateRestartExt};

/// What is installed on this PC.
pub struct Installed {
    pub version: String,
}

/// Why an install did not happen. `code` is one the screen has words for (lib/apps.ts `installErrorText`).
pub struct Failure {
    pub code: &'static str,
    pub message: String,
}

impl Failure {
    fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn install(message: String) -> Self {
        Self::new("install_failed", message)
    }

    fn busy() -> Self {
        Self::new("busy", "このアプリのインストールを実行中です")
    }

    /// Installed, but the app that ran before could not be started again.
    fn launch(entry: &Entry) -> Self {
        Self::new("launch_failed", format!("{} を開けませんでした", entry.name))
    }

    /// Left out because the user did not agree to interrupt its work: the screen says nothing.
    fn cancelled() -> Self {
        Self::new("cancelled", "")
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct App {
    id: &'static str,
    name: &'static str,
    pkg: &'static str,
    description: &'static str,
    releases_url: String,
    installed: Option<String>,
    latest: Option<String>,
    latest_error: Option<String>,
    /// There is no launcher icon to read on a PC; the screen draws the app's logo.
    icon: Option<String>,
    /// Pinohub's own, on Linux: the version that is installed and that it has not restarted into yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pending: Option<String>,
}

#[derive(Serialize)]
pub struct CatalogReply {
    apps: Vec<App>,
    beta: bool,
}

/// The app's own entry: it updates here too, and what is installed is the version that is running.
const SELF_ID: &str = "pinohub";

async fn describe(entry: &'static Entry, check_latest: bool, beta: bool) -> App {
    let found =
        tauri::async_runtime::spawn_blocking(move || platform::installed(entry).map(|i| i.version))
            .await
            .unwrap_or(None);
    let installed = if entry.id == SELF_ID {
        Some(env!("CARGO_PKG_VERSION").to_string())
    } else {
        found
    };
    let (latest, latest_error) = if check_latest {
        // The release is offered only when the file this OS takes is there
        match release::latest_tag(entry, beta, platform::PACKAGE).await {
            Ok(tag) => (tag.map(|t| catalog::version_of(&t).to_string()), None),
            Err(e) => (None, Some(e)),
        }
    } else {
        (None, None)
    };
    App {
        id: entry.id,
        name: entry.name,
        pkg: entry.identifier,
        description: entry.description,
        releases_url: entry.releases_url(),
        installed,
        latest,
        latest_error,
        icon: None,
        pending: None,
    }
}

/// Linux: the version of Pinohub that was installed over the running one; it restarts into it once it can. None on
/// Windows, where the installer ends the running one.
async fn pending_self(app: &AppHandle) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            // Not a development build, whose program no package replaces
            if !app.update_restart().status().replaced {
                return None;
            }
            let installed = platform::installed(catalog::by_id(SELF_ID)?)?;
            newer_than(&installed.version, env!("CARGO_PKG_VERSION"))
        })
        .await
        .ok()
        .flatten()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = app;
        None
    }
}

/// The installed version, as a release names it (dpkg may write `~` for `-`), when it is newer than `than`.
#[cfg(any(target_os = "linux", test))]
fn newer_than(installed: &str, than: &str) -> Option<String> {
    let installed = installed.replace('~', "-");
    catalog::compare_versions(&installed, than)
        .is_gt()
        .then_some(installed)
}

/// The apps, what is installed, and (when asked) the latest versions.
#[tauri::command]
pub async fn catalog(app: AppHandle, check_latest: bool) -> CatalogReply {
    let mut reply = list(check_latest).await;
    let pending = pending_self(&app).await;
    if let Some(own) = reply.apps.iter_mut().find(|a| a.id == SELF_ID) {
        own.pending = pending;
    }
    reply
}

async fn list(check_latest: bool) -> CatalogReply {
    let beta = store::beta();
    let tasks: Vec<_> = catalog::ENTRIES
        .iter()
        .map(|e| tauri::async_runtime::spawn(describe(e, check_latest, beta)))
        .collect();
    let mut apps = Vec::new();
    for t in tasks {
        if let Ok(app) = t.await {
            apps.push(app);
        }
    }
    CatalogReply { apps, beta }
}

/// Pre-releases count as the latest too.
#[tauri::command]
pub fn set_beta(value: bool) -> Result<(), String> {
    store::set_beta(value)
}

/// Where an active install is: downloading/verifying, waiting for the install lock, or installing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Downloading,
    Waiting,
    Installing,
}

#[derive(Serialize)]
pub struct InstallStatusReply {
    states: BTreeMap<String, Phase>,
    /// The apps of a batch that have ended: the screen shows them before the batch answers.
    done: Vec<BatchItemResult>,
}

/// Active installs from the apps screen, keyed by app id.
struct InstallJobs {
    states: Mutex<BTreeMap<String, Phase>>,
    /// How the apps of a batch ended, each until its next install.
    done: Mutex<BTreeMap<String, BatchItemResult>>,
}

impl InstallJobs {
    const fn new() -> Self {
        Self {
            states: Mutex::new(BTreeMap::new()),
            done: Mutex::new(BTreeMap::new()),
        }
    }

    /// Marks `id` as downloading. Returns `false` when `id` is already running.
    fn begin(&self, id: &str) -> bool {
        let mut states = self.states.lock().unwrap_or_else(|e| e.into_inner());
        if states.contains_key(id) {
            return false;
        }
        states.insert(id.to_string(), Phase::Downloading);
        self.done
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        true
    }

    /// Keeps how an app of a batch ended, for `install_status`.
    fn keep(&self, result: &BatchItemResult) {
        self.done
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(result.id.clone(), result.clone());
    }

    fn ended(&self) -> Vec<BatchItemResult> {
        self.done
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect()
    }

    fn set_phase(&self, id: &str, phase: Phase) {
        let mut states = self.states.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = states.get_mut(id) {
            *slot = phase;
        }
    }

    fn end(&self, id: &str) {
        self.states
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
    }

    /// Whether an install of an app other than those of `ids` is going.
    fn busy_besides(&self, ids: &[&str]) -> bool {
        self.states
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .any(|id| !ids.contains(&id.as_str()))
    }

    fn snapshot(&self) -> BTreeMap<String, Phase> {
        self.states
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
}

struct JobGuard<'a> {
    jobs: &'a InstallJobs,
    id: &'a str,
}

impl<'a> JobGuard<'a> {
    fn start(jobs: &'a InstallJobs, id: &'a str) -> Option<Self> {
        jobs.begin(id).then(|| Self { jobs, id })
    }
}

impl Drop for JobGuard<'_> {
    fn drop(&mut self) {
        self.jobs.end(self.id);
    }
}

struct DirGuard {
    path: PathBuf,
    keep: bool,
}

impl Drop for DirGuard {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

static JOBS: InstallJobs = InstallJobs::new();
/// Fair FIFO lock around the OS install step (`dpkg`, NSIS, UAC/polkit prompts).
static INSTALL_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn make_private_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// A private per-app folder for the files being installed (files must not change between check and
/// install, and concurrent apps must not wipe each other's downloads).
fn download_dir_in(base: &Path, id: &str) -> Result<PathBuf, String> {
    make_private_dir(base)?;
    let dir = base.join(id);
    let _ = std::fs::remove_dir_all(&dir);
    make_private_dir(&dir)?;
    Ok(dir)
}

fn downloads_dir(id: &str) -> Result<PathBuf, String> {
    let base = crate::data::layout()
        .ok_or("no cache folder")?
        .downloads_dir();
    download_dir_in(&base, id)
}

/// Reads the file and checks it against its signature. It runs once after the download and once more
/// right before the install, with the install lock held: the file waits in the cache while other apps
/// download or install, and what is installed must be what was checked.
fn verify_file(pubkey: &str, sig: &str, file: &Path) -> Result<(), Failure> {
    let data = std::fs::read(file).map_err(|e| Failure::new("download_failed", e.to_string()))?;
    signature::verify(pubkey, sig, &data).map_err(|e| Failure::new("bad_signature", e))
}

/// Pinohub's own install is in and the app is ending: the install lock stays taken, so no
/// queued install starts another installer (or a UAC prompt) while the app closes.
fn hold_until_exit(guard: tokio::sync::MutexGuard<'static, ()>) {
    std::mem::forget(guard);
}

/// Takes the OS's install step, showing the apps as waiting while another install has it. Not for an async context.
fn install_lock(ids: &[&str]) -> tokio::sync::MutexGuard<'static, ()> {
    if let Ok(guard) = INSTALL_LOCK.try_lock() {
        return guard;
    }
    for id in ids {
        JOBS.set_phase(id, Phase::Waiting);
    }
    INSTALL_LOCK.blocking_lock()
}

/// Pinohub's own update ends the app: the installs that are not of this batch go first.
fn wait_for_other_installs(ids: &[&str]) {
    while JOBS.busy_besides(ids) {
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// This PC, for `running`.
struct Pc {
    app: AppHandle,
    /// The screen that asked for the update; None when nothing is to be asked.
    asker: Option<Asker>,
}

impl running::Os for Pc {
    fn exe(&self, entry: &Entry) -> Option<PathBuf> {
        platform::exe(entry)
    }

    fn status(&self, entry: &Entry) -> Result<Status, client::Error> {
        tauri::async_runtime::block_on(client::status(entry.id))
    }

    fn own_status(&self) -> Option<Status> {
        Some(self.app.update_restart().status())
    }

    fn tailnet(&self) -> bool {
        self.app
            .try_state::<crate::tunnel::Tunnel>()
            .is_some_and(|tunnel| tunnel.status().state == "running")
    }

    fn ask(&self, apps: &[AppWork]) -> bool {
        self.asker.as_ref().is_some_and(|asker| asker.ask(apps))
    }

    fn processes(&self, exe: &Path) -> Vec<Proc> {
        platform::processes(exe)
    }

    fn launch(&self, entry: &'static Entry, hidden: bool) -> Result<(), String> {
        platform::launch(entry, hidden)
    }

    fn after_install(&self, entry: &'static Entry) -> Option<Notice> {
        after_install::run(entry)
    }

    fn keep_results(&self, results: &[BatchItemResult]) {
        keep_results(results);
    }
}

#[cfg(windows)]
impl running::WindowsOs for Pc {
    fn install(&self, entry: &'static Entry, file: &Path) -> Result<(), Failure> {
        platform::install(entry, file)
    }

    fn exit(&self, entry: &Entry, confirmed: Option<&str>) -> Result<client::Exit, client::Error> {
        tauri::async_runtime::block_on(client::exit(entry.id, confirmed))
    }

    fn has_window(&self, processes: &[Proc]) -> bool {
        platform::has_window(processes)
    }

    fn prepare(
        &self,
        confirmed: Option<&str>,
    ) -> Result<tauri_plugin_update_restart::PrepareOutcome, String> {
        tauri::async_runtime::block_on(self.app.update_restart().prepare(confirmed))
            .map_err(|e| e.to_string())
    }

    fn install_self(&self, file: &Path) -> Result<(), Failure> {
        platform::install_self(file, &self.app)
    }

    fn abort(&self) {
        self.app.update_restart().abort();
    }
}

#[cfg(target_os = "linux")]
impl running::LinuxOs for Pc {
    fn install_debs(&self, items: &[(&'static Entry, &str, &Path)]) -> Vec<Result<(), Failure>> {
        platform::install_debs(items)
    }

    fn restart(
        &self,
        entry: &Entry,
        confirmed: Option<&str>,
    ) -> Result<client::Restart, client::Error> {
        tauri::async_runtime::block_on(client::restart(entry.id, confirmed))
    }

    fn terminate(&self, processes: &[Proc]) -> bool {
        platform::terminate(processes)
    }

    fn restart_self(
        &self,
        confirmed: Option<&str>,
    ) -> Result<tauri_plugin_update_restart::RestartOutcome, String> {
        tauri::async_runtime::block_on(self.app.update_restart().restart(confirmed))
            .map_err(|e| e.to_string())
    }

    fn forget_results(&self) {
        store::take_install_results();
    }

    fn restart_later(&self, confirmed: &Confirmed) {
        restart_once_clear(self.app.clone(), confirmed.clone());
    }

    fn installing(&self) -> bool {
        !JOBS.snapshot().is_empty()
    }

    fn pause(&self, time: Duration) {
        std::thread::sleep(time);
    }
}

/// Linux: Pinohub restarts by itself once nothing it would cut is left (`running::restart_when_clear`). The plugin,
/// which only knows Pinohub's own work, is held back meanwhile.
#[cfg(target_os = "linux")]
fn restart_once_clear(app: AppHandle, confirmed: Confirmed) {
    let hold = app.update_restart().hold_restart();
    std::thread::spawn(move || {
        let _hold = hold;
        running::restart_when_clear(&Pc { app, asker: None }, &confirmed);
    });
}

/// Linux: keeps the plugin from restarting Pinohub by itself while that would cut another app's work over its tailnet
/// (`running::hold_own_restart`). The restarts that the screen asks for do not come through here.
#[cfg(target_os = "linux")]
pub fn watch_own_restart(app: AppHandle) {
    std::thread::spawn(move || {
        let pc = Pc { app, asker: None };
        let mut hold = None;
        loop {
            std::thread::sleep(running::LOOK);
            running::hold_own_restart(&pc, &mut hold, || pc.app.update_restart().hold_restart());
        }
    });
}

/// Linux, for the screen's own update button once it installed Pinohub: restarting now would cut another app's work
/// over its tailnet or an install that goes on, or what must not be lost could not be saved. Pinohub restarts by itself
/// once it can. `confirmed`: the work the user agreed to interrupt.
#[tauri::command]
pub fn restart_when_clear(app: AppHandle, confirmed: Confirmed) {
    #[cfg(target_os = "linux")]
    restart_once_clear(app, confirmed);
    #[cfg(not(target_os = "linux"))]
    let _ = (app, confirmed);
}

/// What Pinohub starts gets the home folder as its working folder, not the one Pinohub happens to be in.
fn at_home(command: &mut std::process::Command) -> &mut std::process::Command {
    if let Some(home) = dirs::home_dir() {
        command.current_dir(home);
    }
    command
}

fn keep_results(results: &[BatchItemResult]) {
    let results = results.iter().map(|result| json!(result)).collect();
    if let Err(e) = store::add_install_results(results) {
        crate::diag::warn("apps", &format!("keeping how the installs went: {e}"));
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchItemResult {
    id: String,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    message: Option<String>,
    /// Installed, but the app's step after it left something to the user.
    #[serde(skip_serializing_if = "Option::is_none")]
    notice: Option<Notice>,
}

impl BatchItemResult {
    fn ok(id: &str, version: String) -> Self {
        Self {
            id: id.to_string(),
            ok: true,
            version: Some(version),
            code: None,
            message: None,
            notice: None,
        }
    }

    fn with_notice(mut self, notice: Option<Notice>) -> Self {
        self.notice = notice;
        self
    }

    fn err(id: &str, f: Failure) -> Self {
        Self {
            id: id.to_string(),
            ok: false,
            version: None,
            code: Some(f.code.to_string()),
            message: Some(f.message),
            notice: None,
        }
    }
}

/// Why Pinohub's own update is left out of a batch: it ends or restarts Pinohub, so it goes in only when every other
/// app of the batch made it (the user sees what failed first).
fn held_back(results: &[BatchItemResult]) -> Option<Failure> {
    let failed = |r: &BatchItemResult| !r.ok && r.code.as_deref() != Some("cancelled");
    if results.iter().any(failed) {
        return Some(Failure::new(
            "skipped",
            "他のアプリの更新に失敗したため、Pinohub の更新を中止しました",
        ));
    }
    results.iter().any(|r| !r.ok).then(Failure::cancelled)
}

#[derive(Serialize)]
pub struct BatchInstallReply {
    results: Vec<BatchItemResult>,
    /// Pinohub is ending or restarting for its own update: its new start shows the results.
    restarting: bool,
}

struct PreparedApp {
    entry: &'static Entry,
    version: String,
    file: PathBuf,
    /// The signature the file was checked against (checked again right before the install).
    sig: String,
    /// The two guards are held until the app's install is over: dropping them removes the download and ends the job.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    dir_guard: DirGuard,
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    job_guard: JobGuard<'static>,
}

/// Linux: the debs in one `pkexec dpkg -i`, then `running`. Whether Pinohub restarts.
#[cfg(target_os = "linux")]
fn install_prepared(
    pc: &Pc,
    prepared: Vec<PreparedApp>,
    confirmed: &mut Confirmed,
    results: &mut Vec<BatchItemResult>,
) -> bool {
    if prepared.is_empty() {
        return false;
    }
    let ids: Vec<&str> = prepared.iter().map(|p| p.entry.id).collect();
    if ids.contains(&SELF_ID) {
        wait_for_other_installs(&ids);
    }
    let install_guard = install_lock(&ids);
    for id in &ids {
        JOBS.set_phase(id, Phase::Installing);
    }
    // Pinohub does not restart by itself into its new version while the other apps are still being handled
    let _hold = pc.app.update_restart().hold_restart();
    // Each file once more right before dpkg, with the lock held (they waited in the cache)
    let mut ready = Vec::new();
    for item in prepared {
        match verify_file(item.entry.pubkey, &item.sig, &item.file) {
            Ok(()) => ready.push(item),
            Err(f) => {
                let failed = BatchItemResult::err(item.entry.id, f);
                JOBS.keep(&failed);
                results.push(failed);
            }
        }
    }
    let own = ready.iter().position(|p| p.entry.id == SELF_ID);
    if let Some((i, reason)) = own.zip(held_back(results)) {
        drop(ready.remove(i));
        let skipped = BatchItemResult::err(SELF_ID, reason);
        // Before dpkg: its password prompt may stay open for a while
        JOBS.keep(&skipped);
        results.push(skipped);
    }
    let items: Vec<(&'static Entry, &str, &Path)> = ready
        .iter()
        .map(|p| (p.entry, p.version.as_str(), p.file.as_path()))
        .collect();
    let restarting = running::install_linux(pc, &items, confirmed, results);
    if restarting {
        hold_until_exit(install_guard);
    }
    restarting
}

/// Windows: one app after another (`running`), Pinohub last. Whether Pinohub ends.
#[cfg(windows)]
fn install_prepared(
    pc: &Pc,
    prepared: Vec<PreparedApp>,
    confirmed: &mut Confirmed,
    results: &mut Vec<BatchItemResult>,
) -> bool {
    // Work that began during the downloads
    let ids: Vec<&str> = prepared.iter().map(|p| p.entry.id).collect();
    let left_out = running::recheck(pc, &ids, confirmed);
    let (cancelled, prepared): (Vec<_>, Vec<_>) = prepared
        .into_iter()
        .partition(|p| left_out.contains(p.entry.id));
    for item in cancelled {
        let result = BatchItemResult::err(item.entry.id, Failure::cancelled());
        drop(item);
        JOBS.keep(&result);
        results.push(result);
    }
    let (own, others): (Vec<_>, Vec<_>) = prepared.into_iter().partition(|p| p.entry.id == SELF_ID);

    for item in others {
        let _install_guard = install_lock(&[item.entry.id]);
        JOBS.set_phase(item.entry.id, Phase::Installing);
        let done = verify_file(item.entry.pubkey, &item.sig, &item.file)
            .and_then(|()| running::install_windows(pc, item.entry, &item.file, confirmed));
        let result = match done {
            Ok(notice) => {
                BatchItemResult::ok(item.entry.id, item.version.clone()).with_notice(notice)
            }
            Err(f) => BatchItemResult::err(item.entry.id, f),
        };
        drop(item);
        // Told now: the next app's install takes a while
        JOBS.keep(&result);
        results.push(result);
    }

    let mut restarting = false;
    for mut item in own {
        if let Some(reason) = held_back(results) {
            results.push(BatchItemResult::err(SELF_ID, reason));
            continue;
        }
        wait_for_other_installs(&[SELF_ID]);
        let install_guard = install_lock(&[SELF_ID]);
        JOBS.set_phase(SELF_ID, Phase::Installing);
        if let Err(f) = verify_file(item.entry.pubkey, &item.sig, &item.file) {
            results.push(BatchItemResult::err(SELF_ID, f));
            continue;
        }
        restarting = running::update_self(pc, &item.version, &item.file, confirmed, results);
        if restarting {
            // The detached installer still reads the file
            item.dir_guard.keep = true;
            hold_until_exit(install_guard);
        }
    }
    restarting
}

/// Deduplicates app ids preserving order and moves `self_id` to the end.
fn dedupe_targets(ids: Vec<String>, self_id: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut has_self = false;
    for id in ids {
        if id == self_id {
            has_self = true;
            continue;
        }
        if !out.iter().any(|existing: &String| existing == &id) {
            out.push(id);
        }
    }
    if has_self {
        out.push(self_id.to_string());
    }
    out
}

async fn prepare_app(
    entry: &'static Entry,
    beta: bool,
    job_guard: JobGuard<'static>,
) -> Result<PreparedApp, BatchItemResult> {
    let tag = release::latest_tag(entry, beta, platform::PACKAGE)
        .await
        .map_err(|e| BatchItemResult::err(entry.id, Failure::new("download_failed", e)))?
        .ok_or_else(|| BatchItemResult::err(entry.id, Failure::new("no_release", "")))?;
    let version = catalog::version_of(&tag).to_string();
    let is_self = entry.id == SELF_ID;
    if is_self && !catalog::compare_versions(&version, env!("CARGO_PKG_VERSION")).is_gt() {
        return Err(BatchItemResult::err(
            entry.id,
            Failure::new("no_release", ""),
        ));
    }
    let name = entry.asset_name(&version, platform::PACKAGE);

    let dir = downloads_dir(entry.id)
        .map_err(|e| BatchItemResult::err(entry.id, Failure::new("download_failed", e)))?;
    let dir_guard = DirGuard {
        path: dir.clone(),
        keep: false,
    };
    let file = dir.join(&name);
    let url = entry.download_url(&tag, &name);
    release::download(&url, &file)
        .await
        .map_err(|e| BatchItemResult::err(entry.id, Failure::new("download_failed", e)))?;
    let sig = release::fetch_text(&format!("{url}.sig"))
        .await
        .map_err(|e| {
            BatchItemResult::err(
                entry.id,
                Failure::new("download_failed", format!("署名: {e}")),
            )
        })?;

    let pubkey = entry.pubkey;
    {
        let file = file.clone();
        let sig = sig.clone();
        tauri::async_runtime::spawn_blocking(move || verify_file(pubkey, &sig, &file))
            .await
            .map_err(|e| BatchItemResult::err(entry.id, Failure::install(e.to_string())))?
            .map_err(|f| BatchItemResult::err(entry.id, f))?;
    }

    JOBS.set_phase(entry.id, Phase::Waiting);
    Ok(PreparedApp {
        entry,
        version,
        file,
        sig,
        dir_guard,
        job_guard,
    })
}

/// The event that tells a window that there are results for it to take (`take_install_results`).
const RESULTS_EVENT: &str = "pinohub://install-results";

/// Downloads and verifies all target apps in parallel, then installs them.
/// On Linux, all `.deb` packages share one `pkexec dpkg -i` call (at most one auth prompt).
async fn install(
    app: AppHandle,
    ids: Vec<String>,
    mut confirmed: Confirmed,
    confirm: Channel<ConfirmRequest>,
) -> BatchInstallReply {
    let window = crate::tray::window_id(&app);
    let pc = Pc {
        app: app.clone(),
        asker: Some(Asker {
            channel: confirm,
            app: app.clone(),
            window,
        }),
    };
    let beta = store::beta();
    let ordered = dedupe_targets(ids, SELF_ID);
    let mut results = Vec::new();
    let mut tasks = Vec::new();

    for id in ordered {
        let Some(entry) = catalog::by_id(&id) else {
            results.push(BatchItemResult::err(
                &id,
                Failure::new("unknown_app", format!("unknown app: {id}")),
            ));
            continue;
        };
        let Some(job_guard) = JobGuard::start(&JOBS, entry.id) else {
            results.push(BatchItemResult::err(entry.id, Failure::busy()));
            continue;
        };
        tasks.push(async move {
            let outcome = prepare_app(entry, beta, job_guard).await;
            // Told now: the others are still downloading
            if let Err(fail) = &outcome {
                JOBS.keep(fail);
            }
            outcome
        });
    }

    let mut prepared = Vec::new();
    for outcome in futures_util::future::join_all(tasks).await {
        match outcome {
            Ok(item) => prepared.push(item),
            Err(fail) => results.push(fail),
        }
    }

    let ids: Vec<&'static str> = prepared.iter().map(|p| p.entry.id).collect();
    let before = results.clone();
    let (results, restarting) = tauri::async_runtime::spawn_blocking(move || {
        let restarting = install_prepared(&pc, prepared, &mut confirmed, &mut results);
        (results, restarting)
    })
    .await
    .unwrap_or_else(|e| {
        let msg = e.to_string();
        let failed = ids
            .into_iter()
            .map(|id| BatchItemResult::err(id, Failure::install(msg.clone())));
        (before.into_iter().chain(failed).collect(), false)
    });

    // The window that asked is gone: the next one shows the results
    if !restarting && (window.is_none() || crate::tray::window_id(&app) != window) {
        keep_results(&results);
        let _ = app.emit(RESULTS_EVENT, ());
    }
    BatchInstallReply {
        results,
        restarting,
    }
}

/// Installs or updates the apps. `confirmed`: the work the user agreed to interrupt (`update_work`); `confirm`: where
/// to ask about work that begins later.
#[tauri::command]
pub async fn install_apps(
    app: AppHandle,
    ids: Vec<String>,
    confirmed: Confirmed,
    confirm: Channel<ConfirmRequest>,
) -> BatchInstallReply {
    install(app, ids, confirmed, confirm).await
}

/// Downloads the latest version of the app, checks its signature and installs it.
#[tauri::command]
pub async fn install_app(
    app: AppHandle,
    id: String,
    confirmed: Confirmed,
    confirm: Channel<ConfirmRequest>,
) -> Value {
    let reply = install(app, vec![id.clone()], confirmed, confirm).await;
    match reply.results.into_iter().find(|r| r.id == id) {
        Some(result) => {
            let mut value = json!(result);
            value["restarting"] = reply.restarting.into();
            value
        }
        None => json!({ "ok": false, "code": "install_failed", "message": "" }),
    }
}

/// The work that updating the apps would interrupt, to be confirmed first; empty: nothing to ask.
#[tauri::command]
pub async fn update_work(app: AppHandle, ids: Vec<String>) -> Vec<AppWork> {
    tauri::async_runtime::spawn_blocking(move || {
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        running::survey(&Pc { app, asker: None }, &ids)
    })
    .await
    .unwrap_or_default()
}

/// The answer to a question of an install that is going.
#[tauri::command]
pub fn answer_update_confirm(request: u64, ok: bool) {
    confirm::answer(request, ok);
}

/// How installs ended whose screen could not be told: Pinohub restarted for its own update, or the window was closed.
/// The screen asks and shows it once.
#[tauri::command]
pub async fn take_install_results(app: AppHandle) -> Vec<Value> {
    let installed = pending_self(&app)
        .await
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").into());
    check_own(store::take_install_results(), &installed)
}

/// Pinohub's own update is kept as done before its installer runs. A version newer than the installed one did not go
/// in: Windows started the old one again.
fn check_own(results: Vec<Value>, installed: &str) -> Vec<Value> {
    let failed = |r: &Value| {
        r["id"] == SELF_ID
            && r["ok"] == true
            && r["version"]
                .as_str()
                .is_some_and(|v| catalog::compare_versions(v, installed).is_gt())
    };
    results
        .into_iter()
        .map(|result| {
            if failed(&result) {
                let message = "インストーラーが完了しませんでした".into();
                json!(BatchItemResult::err(SELF_ID, Failure::install(message)))
            } else {
                result
            }
        })
        .collect()
}

/// What installs left to the user before an older Pinohub started again for its own update: the screen asks at its
/// start and shows it once.
#[tauri::command]
pub fn take_install_notices() -> Value {
    store::take_install_notices().unwrap_or_else(|| json!({}))
}

/// Active installs and their phase (`downloading`, `waiting`, `installing`), and the apps of a batch that have ended.
#[tauri::command]
pub fn install_status() -> InstallStatusReply {
    InstallStatusReply {
        states: JOBS.snapshot(),
        done: JOBS.ended(),
    }
}

/// Starts the app.
#[tauri::command]
pub async fn open_catalog_app(id: String) -> Value {
    let Some(entry) = catalog::by_id(&id) else {
        return json!({ "opened": false });
    };
    let opened =
        tauri::async_runtime::spawn_blocking(move || platform::launch(entry, false).is_ok())
            .await
            .unwrap_or(false);
    json!({ "opened": opened })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinohubs_update_that_did_not_go_in_is_not_told_as_done() {
        let kept = vec![
            json!({ "id": "fixplor", "ok": true, "version": "9.0.0" }),
            json!({ "id": "pinohub", "ok": true, "version": "0.3.16-beta.11" }),
        ];
        // The installer failed, and the old version started again
        let told = check_own(kept.clone(), "0.3.16-beta.10");
        assert_eq!(told[0], kept[0]);
        assert_eq!(told[1]["ok"], json!(false));
        assert_eq!(told[1]["code"], json!("install_failed"));
        // It went in (on Linux, also before Pinohub has restarted into it)
        assert_eq!(check_own(kept.clone(), "0.3.16-beta.11"), kept);
        assert_eq!(check_own(kept.clone(), "0.3.16"), kept);
    }

    #[test]
    fn only_a_newer_installed_version_is_waited_for() {
        let than = "0.3.16-beta.10";
        assert_eq!(
            newer_than("0.3.16~beta.11", than).as_deref(),
            Some("0.3.16-beta.11")
        );
        assert_eq!(newer_than("0.3.16", than).as_deref(), Some("0.3.16"));
        assert_eq!(newer_than("0.3.16-beta.10", than), None);
        assert_eq!(newer_than("0.3.15", than), None);
    }

    #[test]
    fn what_pinohub_starts_is_started_in_the_home_folder() {
        let mut command = std::process::Command::new("app");
        assert_eq!(
            at_home(&mut command).get_current_dir(),
            dirs::home_dir().as_deref()
        );
    }

    #[test]
    fn dedupe_targets_preserves_order_and_puts_self_last() {
        let ids = vec![
            "pinohub".to_string(),
            "disnans".to_string(),
            "fixplor".to_string(),
            "disnans".to_string(),
            "pinohub".to_string(),
        ];
        assert_eq!(
            dedupe_targets(ids, "pinohub"),
            vec!["disnans", "fixplor", "pinohub"]
        );
    }

    #[test]
    fn different_apps_run_together_and_same_app_is_refused() {
        let jobs = InstallJobs::new();
        let disnans = JobGuard::start(&jobs, "disnans").unwrap();
        let fixplor = JobGuard::start(&jobs, "fixplor").unwrap();
        assert!(JobGuard::start(&jobs, "disnans").is_none());

        assert_eq!(jobs.snapshot().get("disnans"), Some(&Phase::Downloading));
        assert_eq!(jobs.snapshot().get("fixplor"), Some(&Phase::Downloading));

        jobs.set_phase("disnans", Phase::Installing);
        jobs.set_phase("fixplor", Phase::Waiting);
        assert_eq!(jobs.snapshot().get("disnans"), Some(&Phase::Installing));
        assert_eq!(jobs.snapshot().get("fixplor"), Some(&Phase::Waiting));

        // Pinohub's own update waits for what is not of its batch
        assert!(jobs.busy_besides(&["pinohub", "disnans"]));
        assert!(!jobs.busy_besides(&["pinohub", "disnans", "fixplor"]));

        drop(disnans);
        assert!(!jobs.snapshot().contains_key("disnans"));
        assert_eq!(jobs.snapshot().get("fixplor"), Some(&Phase::Waiting));

        jobs.set_phase("disnans", Phase::Installing);
        assert!(!jobs.snapshot().contains_key("disnans"));

        drop(fixplor);
        assert!(jobs.snapshot().is_empty());
    }

    #[test]
    fn how_an_app_of_a_batch_ended_is_told_until_its_next_install() {
        let jobs = InstallJobs::new();
        let fixplor = JobGuard::start(&jobs, "fixplor").unwrap();
        let result = BatchItemResult::ok("fixplor", "1.0.0".into());
        drop(fixplor);
        jobs.keep(&result);
        assert!(jobs.snapshot().is_empty());
        assert_eq!(jobs.ended(), [result]);
        let _again = JobGuard::start(&jobs, "fixplor").unwrap();
        assert!(jobs.ended().is_empty());
    }

    #[test]
    fn download_dirs_are_isolated_per_app() {
        let base = std::env::temp_dir().join(format!("pinohub-downloads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir_a = download_dir_in(&base, "disnans").unwrap();
        let file_a = dir_a.join("disnans.deb");
        std::fs::write(&file_a, b"a").unwrap();

        let dir_b = download_dir_in(&base, "fixplor").unwrap();
        let file_b = dir_b.join("fixplor.deb");
        std::fs::write(&file_b, b"b").unwrap();

        assert!(file_a.exists());
        assert!(file_b.exists());
        drop(DirGuard {
            path: dir_a,
            keep: false,
        });
        assert!(!file_a.exists());
        assert!(file_b.exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The check before the install reads the file as it is then: a missing file or a signature that
    /// does not match stops the install.
    #[test]
    fn the_check_before_the_install_refuses_what_it_cannot_verify() {
        let dir = std::env::temp_dir().join(format!("pinohub-verify-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pubkey = catalog::by_id("fixplor").unwrap().pubkey;

        let missing = verify_file(pubkey, "aGVsbG8=", &dir.join("gone.deb")).unwrap_err();
        assert_eq!(missing.code, "download_failed");

        let file = dir.join("fixplor.deb");
        std::fs::write(&file, b"not the signed file").unwrap();
        let wrong = verify_file(pubkey, "aGVsbG8=", &file).unwrap_err();
        assert_eq!(wrong.code, "bad_signature");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_batch_result_says_what_is_left_only_when_something_is() {
        let done = BatchItemResult::ok("kakiume", "1.0.0".into());
        let left = done.clone().with_notice(Some(Notice::RestartFcitx5));
        assert_eq!(
            serde_json::to_value(&done).unwrap(),
            json!({ "id": "kakiume", "ok": true, "version": "1.0.0" })
        );
        assert_eq!(
            serde_json::to_value(&left).unwrap(),
            json!({ "id": "kakiume", "ok": true, "version": "1.0.0", "notice": "restartFcitx5" })
        );
    }

    #[test]
    fn pinohub_waits_when_another_app_of_the_batch_did_not_go_in() {
        let ok = BatchItemResult::ok("disnans", "1.0.0".into());
        let failed = BatchItemResult::err("fixplor", Failure::new("download_failed", "x"));
        let cancelled = BatchItemResult::err("fixplor", Failure::cancelled());
        assert!(held_back(&[]).is_none());
        assert!(held_back(std::slice::from_ref(&ok)).is_none());
        let code = |results: &[BatchItemResult]| held_back(results).map(|f| f.code);
        assert_eq!(code(&[ok.clone(), failed.clone()]), Some("skipped"));
        // Cancelled by the user: nothing to say
        assert_eq!(code(&[ok, cancelled.clone()]), Some("cancelled"));
        assert_eq!(code(&[cancelled, failed]), Some("skipped"));
    }

    /// On this PC, against GitHub: `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn the_catalog_lists_what_is_installed_and_the_latest() {
        let reply = tauri::async_runtime::block_on(list(true));
        println!("{}", serde_json::to_string_pretty(&reply).unwrap());
        assert_eq!(reply.apps.len(), 5);
        assert!(reply.apps.iter().all(|a| a.latest.is_some()));
    }
}
