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
}

/// pinohub itself is not here: it updates through its own updater (the settings).
pub const ENTRIES: [Entry; 3] = [
    Entry {
        id: "disnans",
        name: "disnans",
        identifier: "dev.disnans.app",
        repo: "3pino/disnans",
        pubkey: "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEM0Q0ZENDdBREMwM0E4NzUKUldSMXFBUGNldFRQeEE3THkzejBUQzZoTm0ySnBwNU5vWkRKenlpeUVKMGRiUkx4c0ZPWnZsNHMK",
        description: "Discord の代わりの SNS",
    },
    Entry {
        id: "fixplor",
        name: "fixplor",
        identifier: "dev.fixplor.app",
        repo: "3pino/fixplor",
        pubkey: "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDZCMjI1MkMxNUZENDQ5NzcKUldSM1NkUmZ3VklpYS81MFBHL3JFZGVRZStlYVJHMVFLS2dMNVpSNFIxTHdRTWpTSEhRd3FrbTMK",
        description: "ファイルエクスプローラー",
    },
    Entry {
        id: "offsave",
        name: "offsave",
        identifier: "dev.offsave.app",
        repo: "3pino/offsave",
        pubkey: "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IEEyQTY4NDc0NDdFOEZFNEMKUldSTS91aEhkSVNtb3YxdHlUU3lYb3NJYjI4RWJVZ1BpbnNsOHBkMjg2Y2tjSG1STzk2RlhFelcK",
        description: "友達どうしで、スクリーンタイムを見守る",
    },
];

pub fn by_id(id: &str) -> Option<&'static Entry> {
    ENTRIES.iter().find(|e| e.id == id)
}

/// The kind of file an app comes in on a PC. Each OS builds only its own kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Package {
    Deb,
    AppImage,
    /// The NSIS installer (Windows).
    Setup,
}

impl Entry {
    /// The file of a release, as the shared release workflow names it (3pino/works): `<app>_<version>_<suffix>`.
    pub fn asset_name(&self, version: &str, package: Package) -> String {
        let suffix = match package {
            Package::Deb => "amd64.deb",
            Package::AppImage => "amd64.AppImage",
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

/// The newest of the tags.
pub fn newest<'a>(tags: impl IntoIterator<Item = &'a String>) -> Option<&'a String> {
    tags.into_iter().max_by(|a, b| compare_versions(a, b))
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
        assert_eq!(newest(&tags).map(String::as_str), Some("v0.1.46-beta.1"));
    }

    #[test]
    fn file_names_follow_the_release_workflow() {
        let e = by_id("fixplor").unwrap();
        assert_eq!(
            e.asset_name("0.1.45", Package::Deb),
            "fixplor_0.1.45_amd64.deb"
        );
        assert_eq!(
            e.asset_name("0.1.45", Package::AppImage),
            "fixplor_0.1.45_amd64.AppImage"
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
