//! Reading what the system tools print (`dpkg-query`, `reg query`). Pure, so they are tested on every OS.
#![allow(dead_code)]

/// The version `dpkg-query -W -f='${db:Status-Abbrev}\t${Version}\n' <package>` prints for an installed package.
pub fn dpkg_version(out: &str) -> Option<String> {
    let line = out.lines().next()?;
    let (status, version) = line.split_once('\t')?;
    // `ii ` is installed; `rc ` (removed, config left) and others are not
    (status.trim() == "ii" && !version.trim().is_empty()).then(|| version.trim().to_string())
}

/// Whether the installed deb version matches the target release version (`~` and `-` compare equal).
pub fn deb_version_matches(installed: &str, target: &str) -> bool {
    let normalize = |v: &str| v.replace('~', "-");
    super::catalog::compare_versions(&normalize(installed), &normalize(target))
        == std::cmp::Ordering::Equal
}

/// The program of a `.desktop` file: the first word of the first `Exec=` of `[Desktop Entry]`. A deb's executable may
/// be named differently from its package (Disnans installs `disnans-app`; its `disnans` is a helper).
pub fn desktop_exec(text: &str) -> Option<&str> {
    let line = text
        .lines()
        .skip_while(|line| line.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .find_map(|line| line.strip_prefix("Exec="))?;
    let line = line.trim();
    let program = match line.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        None => line.split_whitespace().next()?,
    };
    (!program.is_empty()).then_some(program)
}

/// Picks the most useful error line from `dpkg -i` stderr for one package in a batch.
pub fn deb_error_for(stderr: &str, product: &str) -> String {
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if let Some(line) = lines
        .iter()
        .rev()
        .find(|l| l.contains(product) && l.contains("depends on"))
    {
        return (*line).to_string();
    }
    if let Some(line) = lines
        .iter()
        .rev()
        .find(|l| l.contains("error processing package") && l.contains(product))
    {
        return (*line).to_string();
    }
    lines.last().copied().unwrap_or("dpkg").to_string()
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
    fn deb_batch_helpers() {
        assert!(deb_version_matches("0.1.46-beta.1", "0.1.46-beta.1"));
        assert!(deb_version_matches("0.1.46~beta.1", "0.1.46-beta.1"));
        assert!(!deb_version_matches("0.1.45", "0.1.46"));

        let stderr = "\
dpkg: dependency problems prevent configuration of kakiume-tool:
 kakiume-tool depends on fcitx5; however:
  Package fcitx5 is not installed.

dpkg: error processing package kakiume-tool (--install):
 dependency problems - leaving unconfigured
Errors were encountered while processing:
 kakiume-tool
";
        assert_eq!(
            deb_error_for(stderr, "kakiume-tool"),
            "kakiume-tool depends on fcitx5; however:"
        );
        assert_eq!(
            deb_error_for("dpkg: error: dpkg frontend lock was locked", "disnans"),
            "dpkg: error: dpkg frontend lock was locked"
        );
        assert_eq!(deb_error_for("", "disnans"), "dpkg");
    }

    #[test]
    fn the_program_of_a_desktop_file() {
        let text = "[Desktop Entry]\nName=Disnans\nExec=disnans-app\nType=Application\n";
        assert_eq!(desktop_exec(text), Some("disnans-app"));
        let text = "[Desktop Entry]\nExec=fixplor %U\n[Desktop Action new]\nExec=other\n";
        assert_eq!(desktop_exec(text), Some("fixplor"));
        let text = "[Desktop Entry]\nExec=\"/opt/a b/app\" %U\n";
        assert_eq!(desktop_exec(text), Some("/opt/a b/app"));
        // Only the entry's own, not an action's
        assert_eq!(
            desktop_exec("[Desktop Entry]\n[Desktop Action x]\nExec=a"),
            None
        );
        assert_eq!(desktop_exec(""), None);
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
