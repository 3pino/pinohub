//! GitHub releases: which version is the latest, and the download of a file. No API (so no rate limit):
//! `releases/latest` (its redirect) and `releases.atom`. Only github.com and its asset hosts are talked to.

use super::catalog::{self, Entry, Package};
use reqwest::{redirect::Policy, Client};
use std::{io::Write, path::Path, time::Duration};

const USER_AGENT: &str = concat!("pinohub/", env!("CARGO_PKG_VERSION"));
/// The biggest file taken (an AppImage is the largest, a little over 100 MB).
const MAX_BYTES: u64 = 600 * 1024 * 1024;
const MAX_SIG_BYTES: usize = 16 * 1024;

fn allowed_host(host: &str) -> bool {
    host == "github.com" || host.ends_with(".githubusercontent.com")
}

fn builder() -> reqwest::ClientBuilder {
    Client::builder()
        .user_agent(USER_AGENT)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(30))
}

/// Follows redirects within GitHub's hosts (https only), up to 5.
fn following() -> Result<Client, String> {
    let policy = Policy::custom(|attempt| {
        let ok =
            attempt.url().scheme() == "https" && attempt.url().host_str().is_some_and(allowed_host);
        if attempt.previous().len() >= 5 {
            attempt.error("too many redirects")
        } else if ok {
            attempt.follow()
        } else {
            attempt.error("redirect to a host that is not GitHub's")
        }
    });
    builder()
        .redirect(policy)
        .build()
        .map_err(|e| e.to_string())
}

fn not_following() -> Result<Client, String> {
    builder()
        .redirect(Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())
}

/// How many of the newest tags are looked at for one that is out (see [`published`]).
const CHECKED: usize = 3;

/// Whether the file of `tag` that this PC installs can be downloaded. A draft's files cannot (404), and the atom feed
/// can show a tag while its release is still being made (the builds run, and the release is published at the end:
/// 3pino/works docs/release.md), so such a tag must not be offered: installing it would end in a 404.
/// Only the first answer is read: a redirect to the file when it is there, 404 when it is not.
async fn published(entry: &Entry, tag: &str, package: Package) -> Result<bool, String> {
    let name = entry.asset_name(catalog::version_of(tag), package);
    let status = not_following()?
        .head(entry.download_url(tag, &name))
        .send()
        .await
        .map_err(|e| e.to_string())?
        .status();
    if status == reqwest::StatusCode::NOT_FOUND {
        Ok(false)
    } else if status.is_success() || status.is_redirection() {
        Ok(true)
    } else {
        Err(format!("HTTP {} from {}", status.as_u16(), entry.repo))
    }
}

/// The tag to install: the latest release; with `beta`, the newest of that and the tags in the atom feed
/// (pre-releases too). The newest one whose file (of `package`) can be downloaded counts. `Ok(None)`: none yet.
pub async fn latest_tag(
    entry: &Entry,
    beta: bool,
    package: Package,
) -> Result<Option<String>, String> {
    let latest = {
        let resp = not_following()?
            .get(entry.latest_url())
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let location = resp
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        catalog::tag_from_latest_redirect(entry.repo, location.as_deref())
    };
    let mut tags = if beta {
        atom_tags(entry).await?
    } else {
        Vec::new()
    };
    tags.extend(latest);
    for tag in catalog::newest_first(tags).into_iter().take(CHECKED) {
        if published(entry, &tag, package).await? {
            return Ok(Some(tag));
        }
    }
    Ok(None)
}

/// The tags in the atom feed (the newest releases, pre-releases too).
async fn atom_tags(entry: &Entry) -> Result<Vec<String>, String> {
    let atom = following()?
        .get(entry.atom_url())
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    Ok(catalog::tags_from_atom(entry.repo, &atom))
}

fn check_url(url: &str) -> Result<(), String> {
    let u = reqwest::Url::parse(url).map_err(|e| e.to_string())?;
    if u.scheme() == "https" && u.host_str().is_some_and(allowed_host) {
        Ok(())
    } else {
        Err("not a GitHub address".into())
    }
}

/// A small text file (the `.sig`).
pub async fn fetch_text(url: &str) -> Result<String, String> {
    check_url(url)?;
    let mut resp = following()?
        .get(url)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        if chunk.len() > MAX_SIG_BYTES - bytes.len() {
            return Err("too big".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|_| "not text".into())
}

/// Saves the file at `url` to `dest` (replacing it).
pub async fn download(url: &str, dest: &Path) -> Result<(), String> {
    check_url(url)?;
    let mut resp = following()?
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    if resp.content_length().is_some_and(|n| n > MAX_BYTES) {
        return Err("too big".into());
    }
    let mut file = std::fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut total = 0u64;
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        total += chunk.len() as u64;
        if total > MAX_BYTES {
            return Err("too big".into());
        }
        file.write_all(&chunk).map_err(|e| e.to_string())?;
    }
    file.flush().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_github_hosts_are_allowed() {
        assert!(allowed_host("github.com"));
        assert!(allowed_host("objects.githubusercontent.com"));
        assert!(!allowed_host("evilgithub.com"));
        assert!(!allowed_host("github.com.evil.example"));
        assert!(!allowed_host("githubusercontent.com"));
    }

    /// Against GitHub: `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn the_latest_tag_is_read_from_github() {
        tauri::async_runtime::block_on(async {
            let fixplor = catalog::by_id("fixplor").unwrap();
            let stable = latest_tag(fixplor, false, Package::Deb)
                .await
                .unwrap()
                .unwrap();
            let beta = latest_tag(fixplor, true, Package::Deb)
                .await
                .unwrap()
                .unwrap();
            println!("stable {stable}, beta {beta}");
            assert!(catalog::is_tag(&stable));
            assert!(catalog::compare_versions(&beta, &stable).is_ge());
        });
    }

    /// Against GitHub: the real download (through GitHub's redirect to its asset host) passes the signature.
    #[test]
    #[ignore]
    fn a_real_download_passes_its_signature() {
        tauri::async_runtime::block_on(async {
            let e = catalog::by_id("fixplor").unwrap();
            let tag = latest_tag(e, false, Package::Deb).await.unwrap().unwrap();
            let name = e.asset_name(catalog::version_of(&tag), Package::Deb);
            let url = e.download_url(&tag, &name);
            let dest = std::env::temp_dir().join(format!("pinohub-live-{}", std::process::id()));
            download(&url, &dest).await.unwrap();
            let sig = fetch_text(&format!("{url}.sig")).await.unwrap();
            let data = std::fs::read(&dest).unwrap();
            let _ = std::fs::remove_file(&dest);
            assert!(data.len() > 1_000_000);
            assert_eq!(
                super::super::signature::verify(e.pubkey, &sig, &data),
                Ok(())
            );
        });
    }

    #[test]
    fn urls_are_checked() {
        assert!(
            check_url("https://github.com/3pino/fixplor/releases/download/v1.0.0/x.deb").is_ok()
        );
        assert!(check_url("http://github.com/x").is_err());
        assert!(check_url("https://example.com/x").is_err());
        assert!(check_url("not a url").is_err());
    }
}
