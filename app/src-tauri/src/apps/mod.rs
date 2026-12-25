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

mod after_install;
mod catalog;
#[cfg(target_os = "linux")]
mod linux;
mod parse;
mod release;
mod signature;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
use linux as platform;
#[cfg(windows)]
use windows as platform;

use crate::data::store;
use after_install::Notice;
use catalog::Entry;
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tauri::AppHandle;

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
    }
}

/// The apps, what is installed, and (when asked) the latest versions.
#[tauri::command]
pub async fn catalog(check_latest: bool) -> CatalogReply {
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

/// Pinohub's own installer has started and the app is ending: the install lock stays taken, so no
/// queued install starts another installer (or a UAC prompt) while the app closes.
fn hold_until_exit(guard: tokio::sync::MutexGuard<'static, ()>) {
    std::mem::forget(guard);
}

/// What the install flows ask of the PC ([`Pc`]; the tests put a script there).
trait Os {
    /// The OS's way to install the checked file.
    fn install(&self, entry: &'static Entry, file: &Path) -> Result<(), Failure>;
    /// Pinohub's own: installs it, and the app ends or starts again.
    fn install_self(&self, entry: &'static Entry, file: &Path) -> Result<(), Failure>;
    /// The app's own step (`after_install`).
    fn after_install(&self, entry: &'static Entry) -> Option<Notice>;
    /// All the debs in one `pkexec dpkg -i`.
    #[cfg(target_os = "linux")]
    fn install_debs(&self, items: &[(&'static Entry, &str, &Path)]) -> Vec<Result<(), Failure>>;
    /// Keeps what is left to the user for the next start of Pinohub, which shows it.
    #[cfg(target_os = "linux")]
    fn keep_notices(&self, notices: &BTreeMap<String, Notice>);
    /// Ends Pinohub and starts it again, after its own deb went in.
    #[cfg(target_os = "linux")]
    fn restart(&self);
}

/// This PC.
struct Pc(AppHandle);

impl Os for Pc {
    fn install(&self, entry: &'static Entry, file: &Path) -> Result<(), Failure> {
        platform::install(entry, file)
    }

    fn install_self(&self, entry: &'static Entry, file: &Path) -> Result<(), Failure> {
        platform::install_self(entry, file, &self.0)
    }

    fn after_install(&self, entry: &'static Entry) -> Option<Notice> {
        after_install::run(entry)
    }

    #[cfg(target_os = "linux")]
    fn install_debs(&self, items: &[(&'static Entry, &str, &Path)]) -> Vec<Result<(), Failure>> {
        platform::install_debs(items)
    }

    #[cfg(target_os = "linux")]
    fn keep_notices(&self, notices: &BTreeMap<String, Notice>) {
        if let Err(e) = store::set_install_notices(json!(notices)) {
            crate::diag::warn("apps", &format!("keeping what installs left: {e}"));
        }
    }

    #[cfg(target_os = "linux")]
    fn restart(&self) {
        platform::restart_self(&self.0)
    }
}

/// One app: the OS's install, then the app's own step. Pinohub, which has none, installs and starts again at once.
fn install_one(
    os: &impl Os,
    entry: &'static Entry,
    file: &Path,
) -> Result<Option<Notice>, Failure> {
    if entry.id == SELF_ID {
        return os.install_self(entry, file).map(|()| None);
    }
    os.install(entry, file)?;
    Ok(os.after_install(entry))
}

async fn run_install(app: AppHandle, id: &str) -> Result<(String, Option<Notice>), Failure> {
    let entry = catalog::by_id(id)
        .ok_or_else(|| Failure::new("unknown_app", format!("unknown app: {id}")))?;
    let _job = JobGuard::start(&JOBS, entry.id)
        .ok_or_else(|| Failure::new("busy", "このアプリのインストールを実行中です"))?;

    let tag = release::latest_tag(entry, store::beta(), platform::PACKAGE)
        .await
        .map_err(|e| Failure::new("download_failed", e))?
        .ok_or_else(|| Failure::new("no_release", ""))?;
    let version = catalog::version_of(&tag).to_string();
    let is_self = entry.id == SELF_ID;
    if is_self && !catalog::compare_versions(&version, env!("CARGO_PKG_VERSION")).is_gt() {
        return Err(Failure::new("no_release", ""));
    }
    let name = entry.asset_name(&version, platform::PACKAGE);

    let dir = downloads_dir(entry.id).map_err(|e| Failure::new("download_failed", e))?;
    let mut dir_guard = DirGuard {
        path: dir.clone(),
        keep: false,
    };
    let file = dir.join(&name);
    let url = entry.download_url(&tag, &name);
    release::download(&url, &file)
        .await
        .map_err(|e| Failure::new("download_failed", e))?;
    let sig = release::fetch_text(&format!("{url}.sig"))
        .await
        .map_err(|e| Failure::new("download_failed", format!("署名: {e}")))?;

    let pubkey = entry.pubkey;
    {
        let file = file.clone();
        let sig = sig.clone();
        tauri::async_runtime::spawn_blocking(move || verify_file(pubkey, &sig, &file))
            .await
            .map_err(|e| Failure::install(e.to_string()))??;
    }

    let install_guard = match INSTALL_LOCK.try_lock() {
        Ok(guard) => guard,
        Err(_) => {
            JOBS.set_phase(entry.id, Phase::Waiting);
            INSTALL_LOCK.lock().await
        }
    };
    JOBS.set_phase(entry.id, Phase::Installing);

    let installed = {
        let file = file.clone();
        let os = Pc(app);
        tauri::async_runtime::spawn_blocking(move || -> Result<Option<Notice>, Failure> {
            // Once more, now that it is this file's turn
            verify_file(pubkey, &sig, &file)?;
            // For Pinohub the app ends and starts again (the detached installer on Windows still reads the file)
            install_one(&os, entry, &file)
        })
        .await
        .map_err(|e| Failure::install(e.to_string()))?
    };
    if is_self && installed.is_ok() {
        dir_guard.keep = true;
        hold_until_exit(install_guard);
    }
    let notice = installed?;
    Ok((version, notice))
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    needs_restart: bool,
    /// Installed, but the app's step after it left something to the user.
    #[serde(skip_serializing_if = "Option::is_none")]
    notice: Option<Notice>,
}

impl BatchItemResult {
    fn ok(id: &str, version: String, needs_restart: bool) -> Self {
        Self {
            id: id.to_string(),
            ok: true,
            version: Some(version),
            code: None,
            message: None,
            needs_restart,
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
            needs_restart: false,
            notice: None,
        }
    }
}

/// Pinohub's own update ends or restarts the app, so a batch installs it only when every other app in
/// the batch made it (the user sees the failure first).
fn self_held_back(results: &[BatchItemResult]) -> bool {
    results.iter().any(|r| !r.ok)
}

fn skipped_self() -> BatchItemResult {
    BatchItemResult::err(
        SELF_ID,
        Failure::new(
            "skipped",
            "他のアプリの更新に失敗したため、Pinohub の更新を中止しました",
        ),
    )
}

#[derive(Serialize)]
pub struct BatchInstallReply {
    results: Vec<BatchItemResult>,
}

struct PreparedApp {
    entry: &'static Entry,
    version: String,
    file: PathBuf,
    /// The signature the file was checked against (checked again right before the install).
    sig: String,
    dir_guard: DirGuard,
    job_guard: JobGuard<'static>,
}

/// The Linux batch once the files are checked: the debs in one go, each app's own step, and only then Pinohub's
/// restart for its own update. The restart answers nothing to the screen, so what a step left to the user is kept for
/// the new start to show.
#[cfg(target_os = "linux")]
fn install_ready_debs(os: &impl Os, debs: Vec<PreparedApp>, results: &mut Vec<BatchItemResult>) {
    // (When nothing is left, install_debs runs nothing and answers no outcome)
    let refs: Vec<(&'static Entry, &str, &Path)> = debs
        .iter()
        .map(|p| (p.entry, p.version.as_str(), p.file.as_path()))
        .collect();
    let outcomes: Vec<Result<Option<Notice>, Failure>> = os
        .install_debs(&refs)
        .into_iter()
        .zip(&refs)
        .map(|(outcome, &(entry, ..))| outcome.map(|()| os.after_install(entry)))
        .collect();

    let mut self_succeeded = false;
    let mut other_failed = results.iter().any(|r| !r.ok);
    let mut finished = Vec::new();
    for (item, outcome) in debs.into_iter().zip(outcomes) {
        let PreparedApp {
            entry,
            version,
            dir_guard,
            job_guard,
            ..
        } = item;
        drop(dir_guard);
        drop(job_guard);
        match outcome {
            Ok(_) if entry.id == SELF_ID => self_succeeded = true,
            Err(_) if entry.id != SELF_ID => other_failed = true,
            _ => {}
        }
        finished.push((entry.id, version, outcome));
    }
    for (id, version, outcome) in finished {
        results.push(match outcome {
            Ok(notice) => BatchItemResult::ok(id, version, id == SELF_ID && other_failed)
                .with_notice(notice),
            Err(f) => BatchItemResult::err(id, f),
        });
    }
    if self_succeeded && !other_failed {
        let left: BTreeMap<String, Notice> = results
            .iter()
            .filter_map(|r| Some((r.id.clone(), r.notice?)))
            .collect();
        if !left.is_empty() {
            os.keep_notices(&left);
        }
        os.restart();
    }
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
        return Err(BatchItemResult::err(entry.id, Failure::new("no_release", "")));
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
            BatchItemResult::err(entry.id, Failure::new("download_failed", format!("署名: {e}")))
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

/// Downloads and verifies all target apps in parallel, then installs them.
/// On Linux, all `.deb` packages share one `pkexec dpkg -i` call (at most one auth prompt).
#[tauri::command]
pub async fn install_apps(app: AppHandle, ids: Vec<String>) -> BatchInstallReply {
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
            results.push(BatchItemResult::err(
                entry.id,
                Failure::new("busy", "このアプリのインストールを実行中です"),
            ));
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

    #[cfg(target_os = "linux")]
    {
        let debs = prepared;
        if !debs.is_empty() {
            let _install_guard = match INSTALL_LOCK.try_lock() {
                Ok(guard) => guard,
                Err(_) => {
                    for p in &debs {
                        JOBS.set_phase(p.entry.id, Phase::Waiting);
                    }
                    INSTALL_LOCK.lock().await
                }
            };
            for p in &debs {
                JOBS.set_phase(p.entry.id, Phase::Installing);
            }
            // Each file once more right before dpkg, with the lock held (they waited in the cache)
            let checks: Vec<(&'static str, String, PathBuf)> = debs
                .iter()
                .map(|p| (p.entry.pubkey, p.sig.clone(), p.file.clone()))
                .collect();
            let count = checks.len();
            let rechecked: Vec<Result<(), Failure>> =
                tauri::async_runtime::spawn_blocking(move || {
                    checks
                        .iter()
                        .map(|(pubkey, sig, file)| verify_file(pubkey, sig, file))
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_else(|e| {
                    let msg = e.to_string();
                    (0..count)
                        .map(|_| Err(Failure::install(msg.clone())))
                        .collect()
                });
            let mut ready = Vec::new();
            for (item, check) in debs.into_iter().zip(rechecked) {
                match check {
                    Ok(()) => ready.push(item),
                    Err(f) => {
                        let failed = BatchItemResult::err(item.entry.id, f);
                        JOBS.keep(&failed);
                        results.push(failed);
                    }
                }
            }
            // Pinohub restarts the app once installed: it goes in only when nothing else has failed
            // (as on Windows and Android), else it waits for the next update
            let self_at = ready.iter().position(|p| p.entry.id == SELF_ID);
            if let Some(i) = self_at.filter(|_| self_held_back(&results)) {
                drop(ready.remove(i));
                let skipped = skipped_self();
                // Before dpkg: its password prompt may stay open for a while
                JOBS.keep(&skipped);
                results.push(skipped);
            }
            let ids: Vec<&'static str> = ready.iter().map(|p| p.entry.id).collect();
            let before = results.clone();
            let os = Pc(app.clone());
            results = tauri::async_runtime::spawn_blocking(move || {
                install_ready_debs(&os, ready, &mut results);
                results
            })
            .await
            .unwrap_or_else(|e| {
                let msg = e.to_string();
                let failed = ids
                    .into_iter()
                    .map(|id| BatchItemResult::err(id, Failure::install(msg.clone())));
                before.into_iter().chain(failed).collect()
            });
        }
    }

    #[cfg(windows)]
    {
        let (self_items, regular): (Vec<PreparedApp>, Vec<PreparedApp>) =
            prepared.into_iter().partition(|p| p.entry.id == SELF_ID);

        for item in regular {
            let PreparedApp {
                entry,
                version,
                file,
                sig,
                dir_guard,
                job_guard,
            } = item;
            let _install_guard = match INSTALL_LOCK.try_lock() {
                Ok(guard) => guard,
                Err(_) => {
                    JOBS.set_phase(entry.id, Phase::Waiting);
                    INSTALL_LOCK.lock().await
                }
            };
            JOBS.set_phase(entry.id, Phase::Installing);
            let os = Pc(app.clone());
            let res = tauri::async_runtime::spawn_blocking(
                move || -> Result<Option<Notice>, Failure> {
                    verify_file(entry.pubkey, &sig, &file)?;
                    install_one(&os, entry, &file)
                },
            )
            .await
            .map_err(|e| Failure::install(e.to_string()))
            .and_then(|r| r);
            drop(dir_guard);
            drop(job_guard);
            let result = match res {
                Ok(notice) => BatchItemResult::ok(entry.id, version, false).with_notice(notice),
                Err(f) => BatchItemResult::err(entry.id, f),
            };
            // Told now: the next app's install takes a while
            JOBS.keep(&result);
            results.push(result);
        }

        let other_failed = self_held_back(&results);
        for item in self_items {
            let PreparedApp {
                entry,
                version,
                file,
                sig,
                mut dir_guard,
                job_guard,
            } = item;
            if other_failed {
                drop(dir_guard);
                drop(job_guard);
                results.push(skipped_self());
                continue;
            }
            let install_guard = match INSTALL_LOCK.try_lock() {
                Ok(guard) => guard,
                Err(_) => {
                    JOBS.set_phase(entry.id, Phase::Waiting);
                    INSTALL_LOCK.lock().await
                }
            };
            JOBS.set_phase(entry.id, Phase::Installing);
            let os = Pc(app.clone());
            let res = tauri::async_runtime::spawn_blocking(
                move || -> Result<Option<Notice>, Failure> {
                    verify_file(entry.pubkey, &sig, &file)?;
                    install_one(&os, entry, &file)
                },
            )
            .await
            .map_err(|e| Failure::install(e.to_string()))
            .and_then(|r| r);
            if res.is_ok() {
                dir_guard.keep = true;
                hold_until_exit(install_guard);
            }
            drop(dir_guard);
            drop(job_guard);
            match res {
                Ok(_) => results.push(BatchItemResult::ok(entry.id, version, false)),
                Err(f) => results.push(BatchItemResult::err(entry.id, f)),
            }
        }
    }

    BatchInstallReply { results }
}

/// What installs left to the user before Pinohub started again for its own update, so that the screen never got it:
/// the screen asks at its start and shows it once.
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

/// Downloads the latest version of the app, checks its signature and installs it.
#[tauri::command]
pub async fn install_app(app: AppHandle, id: String) -> Value {
    match run_install(app, &id).await {
        Ok((version, notice)) => {
            let mut reply = json!({ "ok": true, "version": version });
            if let Some(notice) = notice {
                reply["notice"] = json!(notice);
            }
            reply
        }
        Err(f) => json!({ "ok": false, "code": f.code, "message": f.message }),
    }
}

/// Starts the app.
#[tauri::command]
pub async fn open_catalog_app(id: String) -> Value {
    let Some(entry) = catalog::by_id(&id) else {
        return json!({ "opened": false });
    };
    let opened = tauri::async_runtime::spawn_blocking(move || platform::launch(entry).is_ok())
        .await
        .unwrap_or(false);
    json!({ "opened": opened })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let result = BatchItemResult::ok("fixplor", "1.0.0".into(), false);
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

    /// The OS as a script: what is asked of it, in order.
    #[derive(Default)]
    struct Script {
        calls: std::cell::RefCell<Vec<String>>,
        /// The app whose install fails.
        failing: &'static str,
        /// The apps whose own step leaves a restart to the user.
        left: &'static [&'static str],
    }

    impl Script {
        fn say(&self, what: String) {
            self.calls.borrow_mut().push(what);
        }

        fn calls(&self) -> Vec<String> {
            self.calls.borrow().clone()
        }

        fn outcome(&self, entry: &Entry) -> Result<(), Failure> {
            if entry.id == self.failing {
                Err(Failure::install("no".into()))
            } else {
                Ok(())
            }
        }
    }

    impl Os for Script {
        fn install(&self, entry: &'static Entry, _: &Path) -> Result<(), Failure> {
            self.say(format!("install {}", entry.id));
            self.outcome(entry)
        }

        fn install_self(&self, entry: &'static Entry, _: &Path) -> Result<(), Failure> {
            self.say(format!("install_self {}", entry.id));
            self.outcome(entry)
        }

        fn after_install(&self, entry: &'static Entry) -> Option<Notice> {
            self.say(format!("step {}", entry.id));
            self.left
                .contains(&entry.id)
                .then_some(Notice::RestartFcitx5)
        }

        #[cfg(target_os = "linux")]
        fn install_debs(
            &self,
            items: &[(&'static Entry, &str, &Path)],
        ) -> Vec<Result<(), Failure>> {
            let ids: Vec<_> = items.iter().map(|(e, ..)| e.id).collect();
            self.say(format!("install_debs {}", ids.join(" ")));
            items.iter().map(|(e, ..)| self.outcome(e)).collect()
        }

        #[cfg(target_os = "linux")]
        fn keep_notices(&self, notices: &BTreeMap<String, Notice>) {
            let ids: Vec<_> = notices.keys().map(String::as_str).collect();
            self.say(format!("keep {}", ids.join(" ")));
        }

        #[cfg(target_os = "linux")]
        fn restart(&self) {
            self.say("restart".into());
        }
    }

    fn entry(id: &str) -> &'static Entry {
        catalog::by_id(id).unwrap()
    }

    /// Checked debs, as a batch has them before dpkg.
    #[cfg(target_os = "linux")]
    fn ready(ids: &[&str]) -> Vec<PreparedApp> {
        static JOBS_OF_TEST: InstallJobs = InstallJobs::new();
        ids.iter()
            .map(|id| PreparedApp {
                entry: entry(id),
                version: "9.9.9".into(),
                file: PathBuf::from(format!("/nowhere/{id}.deb")),
                sig: String::new(),
                dir_guard: DirGuard {
                    path: PathBuf::new(),
                    keep: true,
                },
                job_guard: JobGuard {
                    jobs: &JOBS_OF_TEST,
                    id: entry(id).id,
                },
            })
            .collect()
    }

    #[test]
    fn a_single_update_runs_the_apps_step_after_the_install() {
        let file = Path::new("/nowhere/file");
        let os = Script {
            left: &["kakiume"],
            ..Default::default()
        };
        let notice = install_one(&os, entry("kakiume"), file).ok();
        assert_eq!(notice, Some(Some(Notice::RestartFcitx5)));
        assert_eq!(os.calls(), ["install kakiume", "step kakiume"]);
        // Not after an install that failed
        let os = Script {
            failing: "kakiume",
            ..Default::default()
        };
        assert!(install_one(&os, entry("kakiume"), file).is_err());
        assert_eq!(os.calls(), ["install kakiume"]);
        // Pinohub installs and starts again at once: it has no step of its own
        let os = Script::default();
        assert!(install_one(&os, entry(SELF_ID), file).is_ok());
        assert_eq!(os.calls(), ["install_self pinohub"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_batch_runs_each_step_and_keeps_what_is_left_before_pinohub_restarts() {
        let os = Script {
            left: &["kakiume"],
            ..Default::default()
        };
        let mut results = Vec::new();
        install_ready_debs(&os, ready(&["kakiume", "fixplor", SELF_ID]), &mut results);
        assert_eq!(
            os.calls(),
            [
                "install_debs kakiume fixplor pinohub",
                "step kakiume",
                "step fixplor",
                "step pinohub",
                "keep kakiume",
                "restart",
            ]
        );
        assert_eq!(results[0].notice, Some(Notice::RestartFcitx5));
        // Nothing left: nothing kept
        let os = Script::default();
        install_ready_debs(&os, ready(&["kakiume", SELF_ID]), &mut Vec::new());
        assert_eq!(
            os.calls(),
            [
                "install_debs kakiume pinohub",
                "step kakiume",
                "step pinohub",
                "restart",
            ]
        );
        // Another app failed: no restart, the screen gets the results
        let os = Script {
            failing: "fixplor",
            left: &["kakiume"],
            ..Default::default()
        };
        let mut results = Vec::new();
        install_ready_debs(&os, ready(&["kakiume", "fixplor", SELF_ID]), &mut results);
        assert_eq!(
            os.calls(),
            [
                "install_debs kakiume fixplor pinohub",
                "step kakiume",
                "step pinohub",
            ]
        );
        assert!(!results[1].ok && results[2].needs_restart);
    }

    #[test]
    fn a_batch_result_says_what_is_left_only_when_something_is() {
        let done = BatchItemResult::ok("kakiume", "1.0.0".into(), false);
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
    fn pinohub_waits_when_another_app_of_the_batch_failed() {
        let ok = BatchItemResult::ok("disnans", "1.0.0".into(), false);
        let failed = BatchItemResult::err("fixplor", Failure::new("download_failed", "x"));
        assert!(!self_held_back(&[]));
        assert!(!self_held_back(std::slice::from_ref(&ok)));
        assert!(self_held_back(&[ok, failed]));

        let skipped = skipped_self();
        assert_eq!(skipped.id, SELF_ID);
        assert!(!skipped.ok);
        assert_eq!(skipped.code.as_deref(), Some("skipped"));
        assert!(!skipped.needs_restart);
    }

    /// On this PC, against GitHub: `cargo test -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn the_catalog_lists_what_is_installed_and_the_latest() {
        let reply = tauri::async_runtime::block_on(super::catalog(true));
        println!("{}", serde_json::to_string_pretty(&reply).unwrap());
        assert_eq!(reply.apps.len(), 5);
        assert!(reply.apps.iter().all(|a| a.latest.is_some()));
    }
}
