//! The programs the display uses, taken at the first use: adb (Google's platform-tools) and, on Windows, ffmpeg
//! (BtbN's builds). They are not in the installer: ffmpeg alone is about 90 MB. Each is checked and put in
//! `~/.3pino-works/pinohub/app/tools/display/` (development/data.md).
//!
//! - adb: Google's download has no checksum to check against, so it is taken over HTTPS from Google as it is.
//! - ffmpeg: the release's `checksums.sha256` names the archive's SHA-256, which is checked.

use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncWriteExt;

#[cfg(windows)]
const ADB_URL: &str = "https://dl.google.com/android/repository/platform-tools-latest-windows.zip";
#[cfg(not(windows))]
const ADB_URL: &str = "https://dl.google.com/android/repository/platform-tools-latest-linux.zip";

const ADB_EXE: &str = if cfg!(windows) { "adb.exe" } else { "adb" };
const FFMPEG_NAME: &str = "ffmpeg-n8.1-latest-win64-gpl-shared-8.1.zip";
const FFMPEG_BASE: &str = "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest";

pub fn dir() -> Option<PathBuf> {
    crate::data::layout().map(|l| l.display_tools_dir())
}

pub fn adb_exe(dir: &Path) -> PathBuf {
    dir.join("adb").join(ADB_EXE)
}

pub fn ffmpeg_exe(dir: &Path) -> PathBuf {
    dir.join("ffmpeg").join("bin").join("ffmpeg.exe")
}

/// The SHA-256 that `checksums.sha256` (lines of `<hash>  <file>`) names for [name].
pub fn expected_hash(checksums: &str, name: &str) -> Option<String> {
    checksums.lines().find_map(|line| {
        let mut words = line.split_whitespace();
        let hash = words.next()?;
        let file = words.next()?.trim_start_matches('*');
        (file == name).then(|| hash.to_ascii_lowercase())
    })
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(concat!("pinohub/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())
}

/// Takes [url] to [to]; its SHA-256. [progress] gets the percent.
async fn download(url: &str, to: &Path, progress: &impl Fn(u8)) -> Result<String, String> {
    let response = client()?
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("ダウンロードできません（{e}）"))?;
    let total = response.content_length().unwrap_or(0);
    let mut file = tokio::fs::File::create(to)
        .await
        .map_err(|e| format!("ファイルを書けません（{e}）"))?;
    let mut hasher = Sha256::new();
    let mut stream = response.bytes_stream();
    let mut done = 0u64;
    let mut shown = 101u8;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("ダウンロードできません（{e}）"))?;
        hasher.update(&chunk);
        file.write_all(&chunk)
            .await
            .map_err(|e| format!("ファイルを書けません（{e}）"))?;
        done += chunk.len() as u64;
        if let Some(percent) = (done * 100).checked_div(total) {
            let percent = percent.min(100) as u8;
            if percent != shown {
                shown = percent;
                progress(percent);
            }
        }
    }
    file.flush()
        .await
        .map_err(|e| format!("ファイルを書けません（{e}）"))?;
    Ok(hex(&hasher.finalize()))
}

async fn text(url: &str) -> Result<String, String> {
    client()?
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("ダウンロードできません（{e}）"))?
        .text()
        .await
        .map_err(|e| format!("ダウンロードできません（{e}）"))
}

/// Unpacks a zip into [to], without its top folder. The programs stay ones that can be run.
#[cfg(not(windows))]
fn extract(zip: &Path, to: &Path) -> Result<(), String> {
    let failed = |e: &dyn std::fmt::Display| format!("zip を展開できません（{e}）");
    let file = std::fs::File::open(zip).map_err(|e| failed(&e))?;
    zip::ZipArchive::new(file)
        .and_then(|mut archive| {
            archive.extract_unwrapped_root_dir(to, zip::read::root_dir_common_filter)
        })
        .map_err(|e| failed(&e))
}

/// Unpacks a zip into [to], without its top folder (Windows 10 and later have `tar`, which reads zip and is far
/// quicker than PowerShell's `Expand-Archive`).
#[cfg(windows)]
fn extract(zip: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("フォルダを作成できません（{e}）"))?;
    let system = std::env::var_os("SystemRoot").map(PathBuf::from);
    let tar = system
        .map(|s| s.join("System32").join("tar.exe"))
        .filter(|p| p.exists())
        .unwrap_or_else(|| PathBuf::from("tar"));
    let mut command = std::process::Command::new(tar);
    command
        .arg("-xf")
        .arg(zip)
        .arg("-C")
        .arg(to)
        .arg("--strip-components")
        .arg("1")
        .stdin(std::process::Stdio::null());
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(super::CREATE_NO_WINDOW);
    }
    let out = tauri_kit::session_end::output(&mut command)
        .map_err(|e| format!("zip を展開できません（{e}）"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "zip を展開できません（{}）",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Unpacks the archive next to [target] and puts it in place, so that a half-done unpack is never what runs.
async fn install(zip: PathBuf, target: PathBuf) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let staging = target.with_extension("new");
        let _ = std::fs::remove_dir_all(&staging);
        extract(&zip, &staging)?;
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&staging, &target)
            .map_err(|e| format!("フォルダを移動できません（{e}）"))?;
        let _ = std::fs::remove_file(&zip);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// One at a time: a device that is joined makes adb taken, and a use that starts at the same moment waits for it.
static ADB_TAKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// adb, taken when it is not there. [progress] gets the percent of the download.
pub async fn ensure_adb(progress: impl Fn(u8)) -> Result<PathBuf, String> {
    let _taking = ADB_TAKING.lock().await;
    let dir = dir().ok_or("保存先を取得できません")?;
    let exe = adb_exe(&dir);
    if exe.exists() {
        return Ok(exe);
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("フォルダを作成できません（{e}）"))?;
    let zip = dir.join("adb.zip");
    download(ADB_URL, &zip, &progress).await?;
    install(zip, dir.join("adb")).await?;
    Ok(exe)
}

/// ffmpeg, taken when it is not there; its archive is checked against the release's checksum.
pub async fn ensure_ffmpeg(progress: impl Fn(u8)) -> Result<PathBuf, String> {
    let dir = dir().ok_or("保存先を取得できません")?;
    let exe = ffmpeg_exe(&dir);
    if exe.exists() {
        return Ok(exe);
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("フォルダを作成できません（{e}）"))?;
    let checksums = text(&format!("{FFMPEG_BASE}/checksums.sha256")).await?;
    let expected =
        expected_hash(&checksums, FFMPEG_NAME).ok_or("ffmpeg のチェックサムが見つかりません")?;
    let zip = dir.join("ffmpeg.zip");
    let actual = download(&format!("{FFMPEG_BASE}/{FFMPEG_NAME}"), &zip, &progress).await?;
    if actual != expected {
        let _ = std::fs::remove_file(&zip);
        return Err("ffmpeg のチェックサムが一致しません".to_string());
    }
    install(zip, dir.join("ffmpeg")).await?;
    Ok(exe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_hash_of_a_file() {
        let sums = "AAAA11  ffmpeg-master-latest-win64-gpl.zip\n\
                    bbbb22 *ffmpeg-n8.1-latest-win64-gpl-shared-8.1.zip\n\n";
        assert_eq!(
            expected_hash(sums, "ffmpeg-n8.1-latest-win64-gpl-shared-8.1.zip"),
            Some("bbbb22".to_string())
        );
        assert_eq!(
            expected_hash(sums, "ffmpeg-master-latest-win64-gpl.zip"),
            Some("aaaa11".to_string())
        );
        assert_eq!(expected_hash(sums, "other.zip"), None);
    }

    #[test]
    fn the_programs_are_where_the_unpack_leaves_them() {
        let dir = Path::new("base");
        assert_eq!(adb_exe(dir), Path::new("base").join("adb").join(ADB_EXE));
        assert_eq!(
            ffmpeg_exe(dir),
            Path::new("base")
                .join("ffmpeg")
                .join("bin")
                .join("ffmpeg.exe")
        );
    }

    #[test]
    fn hex_is_lowercase_and_padded() {
        assert_eq!(hex(&[0, 15, 255]), "000fff");
    }
}
