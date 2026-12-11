//! Reading what the system tools print (`dpkg-query`, `reg query`). Pure, so they are tested on every OS.
#![allow(dead_code)]

/// The version `dpkg-query -W -f='${db:Status-Abbrev}\t${Version}\n' <package>` prints for an installed package.
pub fn dpkg_version(out: &str) -> Option<String> {
    let line = out.lines().next()?;
    let (status, version) = line.split_once('\t')?;
    // `ii ` is installed; `rc ` (removed, config left) and others are not
    (status.trim() == "ii" && !version.trim().is_empty()).then(|| version.trim().to_string())
}

/// The version in the name of a file pinohub placed: `<id>_<version>_amd64.AppImage`.
pub fn appimage_version(id: &str, file_name: &str) -> Option<String> {
    let rest = file_name.strip_prefix(id)?.strip_prefix('_')?;
    let version = rest.strip_suffix("_amd64.AppImage")?;
    super::catalog::is_tag(version).then(|| version.to_string())
}

/// A value of `reg query <key>`: `    DisplayVersion    REG_SZ    0.1.45`.
pub fn reg_value(out: &str, name: &str) -> Option<String> {
    for line in out.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix(name) else {
            continue;
        };
        if !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let rest = rest.trim_start();
        let Some((kind, value)) = rest.split_once(char::is_whitespace) else {
            continue;
        };
        if kind.starts_with("REG_") {
            return Some(value.trim().to_string());
        }
    }
    None
}

/// `"C:\Users\a\AppData\Local\fixplor"` -> `C:\Users\a\AppData\Local\fixplor`.
pub fn unquote(s: &str) -> &str {
    s.trim().trim_matches('"')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpkg() {
        assert_eq!(dpkg_version("ii \t0.1.43\n").as_deref(), Some("0.1.43"));
        assert_eq!(
            dpkg_version("ii \t0.1.46-beta.1\n").as_deref(),
            Some("0.1.46-beta.1")
        );
        assert_eq!(dpkg_version("rc \t0.1.43\n"), None);
        assert_eq!(dpkg_version(""), None);
        assert_eq!(dpkg_version("ii \t\n"), None);
    }

    #[test]
    fn appimage_names() {
        assert_eq!(
            appimage_version("fixplor", "fixplor_0.1.45_amd64.AppImage").as_deref(),
            Some("0.1.45")
        );
        assert_eq!(
            appimage_version("fixplor", "fixplor_0.1.46-beta.1_amd64.AppImage").as_deref(),
            Some("0.1.46-beta.1")
        );
        assert_eq!(
            appimage_version("fixplor", "disnans_0.2.89_amd64.AppImage"),
            None
        );
        assert_eq!(
            appimage_version("fixplor", "fixplor_x_amd64.AppImage"),
            None
        );
        assert_eq!(
            appimage_version("fixplor", "fixplor_0.1.45_amd64.AppImage.sig"),
            None
        );
    }

    #[test]
    fn registry() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\fixplor\r\n    DisplayName    REG_SZ    fixplor\r\n    DisplayVersion    REG_SZ    0.1.45\r\n    InstallLocation    REG_SZ    \"C:\\Users\\a b\\AppData\\Local\\fixplor\"\r\n    MainBinaryName    REG_SZ    fixplor.exe\r\n    NoModify    REG_DWORD    0x1\r\n";
        assert_eq!(reg_value(out, "DisplayVersion").as_deref(), Some("0.1.45"));
        assert_eq!(
            reg_value(out, "MainBinaryName").as_deref(),
            Some("fixplor.exe")
        );
        assert_eq!(
            unquote(&reg_value(out, "InstallLocation").unwrap()),
            "C:\\Users\\a b\\AppData\\Local\\fixplor"
        );
        assert_eq!(reg_value(out, "Display"), None);
        assert_eq!(reg_value(out, "Missing"), None);
    }
}
