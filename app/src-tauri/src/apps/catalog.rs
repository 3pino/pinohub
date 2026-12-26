//! The 3pino Works apps pinohub installs and updates on a PC (the Android side is `installer/Catalog.kt`).
//! Each comes from the GitHub releases of one repository, and every file must carry a signature
//! made with the pinned key (the `updater` public key of the app's `tauri.conf.json`).

/// One app of the catalog.
pub struct Entry {
    pub id: &'static str,
    pub name: &'static str,
    /// The bundle identifier (shown as `pkg` on the screen, like Android's package).
    pub identifier: &'static str,
    /// owner/name on GitHub.
    pub repo: &'static str,
    /// The minisign public key the releases are signed with, as in `plugins.updater.pubkey` (base64).
    pub pubkey: &'static str,
    pub description: &'static str,
    /// The name the app's installer gives it: the deb's package and its executable, and the Windows uninstall key
    /// (the `productName` of its `tauri.conf.json`). The id for most apps.
    pub product: &'static str,
    /// Whether the installer is for every user of the PC (it needs the administrator's rights on Windows).
    #[cfg_attr(not(windows), allow(dead_code))]
    pub machine_wide: bool,
    /// What the app needs once it is installed or updated (`after_install`); none for most.
    pub after_install: Option<AfterInstall>,
    /// Whether it stays in the tray with its window closed and starts that way with `--hidden`. A version without the
    /// update mechanism that ran without a window is opened again with it.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub tray: bool,
}

/// A step an app needs after it was installed or updated, run from its installed program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterInstall {
    /// An input method: fcitx5 must be restarted to load the new files (`kakiume-tool --reload-ime`: exit 0 done, 2 a
    /// version without the option, anything else by hand). Linux only.
    ReloadIme,
}

impl AfterInstall {
    /// The arguments of the app's program.
    pub fn args(self) -> &'static [&'static str] {
        match self {
            Self::ReloadIme => &["--reload-ime"],
        }
    }
}

// ENTRIES: from 3pino/works apps.json (written by scripts/works-apps.mjs)
include!("catalog_entries.rs");

pub fn by_id(id: &str) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.id == id)
}

/// The kind of file an app comes in on a PC. Each OS builds only its own kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Package {
    Deb,
    /// The NSIS installer (Windows).
    Setup,
}

impl Entry {
    /// The file of a release, as the shared release workflow names it (3pino/works): `<app>_<version>_<suffix>`.
    pub fn asset_name(&self, version: &str, package: Package) -> String {
        let suffix = match package {
            Package::Deb => "amd64.deb",
            Package::Setup => "x64-setup.exe",
        };
        format!("{}_{}_{}", self.id, version, suffix)
    }

    pub fn download_url(&self, tag: &str, file: &str) -> String {
        format!(
            "https://github.com/{}/releases/download/{}/{}",
            self.repo, tag, file
        )
    }

    pub fn releases_url(&self) -> String {
        format!("https://github.com/{}/releases", self.repo)
    }

    pub fn latest_url(&self) -> String {
        format!("https://github.com/{}/releases/latest", self.repo)
    }

    pub fn atom_url(&self) -> String {
        format!("https://github.com/{}/releases.atom", self.repo)
    }
}

/// `v1.2.3` -> `1.2.3`.
pub fn version_of(tag: &str) -> &str {
    tag.strip_prefix('v').unwrap_or(tag)
}

/// Whether this looks like a version tag: `v?N.N(.N(.N))` and an optional `-pre` or `+build`.
pub fn is_tag(tag: &str) -> bool {
    let s = tag.strip_prefix('v').unwrap_or(tag);
    let (core, rest) = match s.find(['-', '+']) {
        Some(i) => (&s[..i], Some(&s[i + 1..])),
        None => (s, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    if !(2..=4).contains(&parts.len())
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return false;
    }
    match rest {
        None => true,
        Some(r) => {
            !r.is_empty()
                && r.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        }
    }
}

/// The tag in the address GitHub redirects `/releases/latest` to (`https://github.com/<repo>/releases/tag/<tag>`).
pub fn tag_from_latest_redirect(repo: &str, location: Option<&str>) -> Option<String> {
    let prefix = format!("https://github.com/{repo}/releases/tag/");
    let rest = location?.strip_prefix(prefix.as_str())?;
    let tag = rest.split(['?', '#']).next()?;
    is_tag(tag).then(|| tag.to_string())
}

/// The tags in a repository's `releases.atom` (the newest releases, pre-releases included; no API, so no rate limit).
pub fn tags_from_atom(repo: &str, atom: &str) -> Vec<String> {
    let needle = format!("href=\"https://github.com/{repo}/releases/tag/");
    let mut tags: Vec<String> = Vec::new();
    let mut rest = atom;
    while let Some(i) = rest.find(&needle) {
        rest = &rest[i + needle.len()..];
        let end = rest.find('"').unwrap_or(rest.len());
        let tag = rest[..end].split(['?', '#']).next().unwrap_or("");
        if is_tag(tag) && !tags.iter().any(|t| t == tag) {
            tags.push(tag.to_string());
        }
    }
    tags
}

/// Compares dotted versions (`0.2.10` > `0.2.9`). A pre-release sorts before its release, and pre-releases
/// compare part by part as semver does (`beta.10` > `beta.9`). Same as Catalog.kt and lib/apps.ts.
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    fn split(v: &str) -> (Vec<u64>, String) {
        let s = v.strip_prefix('v').unwrap_or(v);
        let s = s.split('+').next().unwrap_or("");
        let (core, pre) = match s.find('-') {
            Some(i) => (&s[..i], s[i + 1..].to_string()),
            None => (s, String::new()),
        };
        (
            core.split('.').map(|x| x.parse().unwrap_or(0)).collect(),
            pre,
        )
    }
    let (ca, pa) = split(a);
    let (cb, pb) = split(b);
    for i in 0..ca.len().max(cb.len()) {
        let d = ca.get(i).unwrap_or(&0).cmp(cb.get(i).unwrap_or(&0));
        if d != Ordering::Equal {
            return d;
        }
    }
    match (pa.is_empty(), pb.is_empty()) {
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        _ => {}
    }
    let xa: Vec<&str> = pa.split('.').collect();
    let xb: Vec<&str> = pb.split('.').collect();
    for i in 0..xa.len().max(xb.len()) {
        let Some(p) = xa.get(i) else {
            return Ordering::Less;
        };
        let Some(q) = xb.get(i) else {
            return Ordering::Greater;
        };
        let d = match (p.parse::<u64>(), q.parse::<u64>()) {
            (Ok(n), Ok(m)) => n.cmp(&m),
            (Ok(_), Err(_)) => Ordering::Less,
            (Err(_), Ok(_)) => Ordering::Greater,
            _ => p.cmp(q),
        };
        if d != Ordering::Equal {
            return d;
        }
    }
    Ordering::Equal
}

/// The tags, the newest first, each once.
pub fn newest_first(mut tags: Vec<String>) -> Vec<String> {
    tags.sort_by(|a, b| compare_versions(b, a));
    tags.dedup();
    tags
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering::*;

    #[test]
    fn versions_compare_as_semver() {
        assert_eq!(compare_versions("0.2.10", "0.2.9"), Greater);
        assert_eq!(compare_versions("v1.0.0", "1.0.0"), Equal);
        assert_eq!(compare_versions("0.2.0-beta.10", "0.2.0-beta.9"), Greater);
        assert_eq!(compare_versions("0.2.0-beta.1", "0.2.0"), Less);
        assert_eq!(compare_versions("0.2.0", "0.1.99"), Greater);
        assert_eq!(compare_versions("0.2.0-beta", "0.2.0-beta.1"), Less);
        assert_eq!(compare_versions("0.2.0-alpha", "0.2.0-beta"), Less);
        assert_eq!(compare_versions("0.2.0-1", "0.2.0-beta"), Less);
        assert_eq!(compare_versions("0.2", "0.2.0"), Equal);
    }

    #[test]
    fn tags_are_recognised() {
        for ok in ["v0.1.45", "0.1", "v0.1.46-beta.1", "v1.2.3.4", "v1.0.0+5"] {
            assert!(is_tag(ok), "{ok}");
        }
        for bad in [
            "",
            "latest",
            "v1",
            "v1.2.3.4.5",
            "v1..2",
            "v1.2-",
            "v1.2/x",
            "nightly-1",
        ] {
            assert!(!is_tag(bad), "{bad}");
        }
    }

    #[test]
    fn reads_the_tag_of_the_latest_redirect() {
        let r = "3pino/fixplor";
        assert_eq!(
            tag_from_latest_redirect(
                r,
                Some("https://github.com/3pino/fixplor/releases/tag/v0.1.45")
            )
            .as_deref(),
            Some("v0.1.45")
        );
        assert_eq!(
            tag_from_latest_redirect(
                r,
                Some("https://github.com/3pino/fixplor/releases/tag/v0.1.45?x=1")
            )
            .as_deref(),
            Some("v0.1.45")
        );
        assert_eq!(
            tag_from_latest_redirect(
                r,
                Some("https://github.com/other/fixplor/releases/tag/v0.1.45")
            ),
            None
        );
        assert_eq!(
            tag_from_latest_redirect(r, Some("https://github.com/3pino/fixplor/releases")),
            None
        );
        assert_eq!(tag_from_latest_redirect(r, None), None);
    }

    #[test]
    fn reads_the_tags_of_the_atom() {
        let atom = r#"<feed>
<entry><link rel="alternate" type="text/html" href="https://github.com/3pino/fixplor/releases/tag/v0.1.46-beta.1"/></entry>
<entry><link rel="alternate" type="text/html" href="https://github.com/3pino/fixplor/releases/tag/v0.1.45"/></entry>
<entry><link rel="alternate" type="text/html" href="https://github.com/3pino/fixplor/releases/tag/v0.1.45"/></entry>
<entry><link rel="alternate" type="text/html" href="https://github.com/3pino/fixplor/releases/tag/nightly"/></entry>
<entry><link href="https://github.com/other/x/releases/tag/v9.9.9"/></entry>
</feed>"#;
        let tags = tags_from_atom("3pino/fixplor", atom);
        assert_eq!(tags, vec!["v0.1.46-beta.1", "v0.1.45"]);
    }

    #[test]
    fn the_newest_tag_comes_first() {
        let tags = [
            "v0.1.45",
            "v0.1.46-beta.2",
            "v0.1.46-beta.10",
            "v0.1.45",
            "v0.1.46",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            newest_first(tags),
            ["v0.1.46", "v0.1.46-beta.10", "v0.1.46-beta.2", "v0.1.45"]
        );
    }

    #[test]
    fn kakiume_is_installed_for_every_user_under_its_product_name() {
        let e = by_id("kakiume").unwrap();
        // Its deb package, executable and Windows uninstall key are the product name, not the id
        assert_eq!(e.product, "kakiume-tool");
        assert!(e.machine_wide);
        // An input method is restarted after it is installed; the others need nothing
        assert_eq!(e.after_install, Some(AfterInstall::ReloadIme));
        assert!(ENTRIES.iter().all(|other| other.id == "kakiume" || other.after_install.is_none()));
        assert_eq!(
            e.asset_name("0.11.11-beta.1", Package::Deb),
            "kakiume_0.11.11-beta.1_amd64.deb"
        );
        assert_eq!(
            e.asset_name("0.11.10", Package::Setup),
            "kakiume_0.11.10_x64-setup.exe"
        );
        // The others are named by their id, and are installed for the user
        let f = by_id("fixplor").unwrap();
        assert_eq!(f.product, "fixplor");
        assert!(!f.machine_wide);
    }

    #[test]
    fn file_names_follow_the_release_workflow() {
        let e = by_id("fixplor").unwrap();
        assert_eq!(
            e.asset_name("0.1.45", Package::Deb),
            "fixplor_0.1.45_amd64.deb"
        );
        assert_eq!(
            e.asset_name("0.1.45", Package::Setup),
            "fixplor_0.1.45_x64-setup.exe"
        );
        assert_eq!(
            e.download_url("v0.1.45", &e.asset_name("0.1.45", Package::Deb)),
            "https://github.com/3pino/fixplor/releases/download/v0.1.45/fixplor_0.1.45_amd64.deb"
        );
    }
}
