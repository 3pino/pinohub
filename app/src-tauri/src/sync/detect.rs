//! Whether another synchronisation tool keeps a folder, by the marks it leaves there. Two tools on one folder see
//! each other's work as changes of their own, so the add dialog says so.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

/// How far below the folder a mark is looked for, and how many entries at most are read.
const DEPTH: usize = 3;
const MOST_ENTRIES: usize = 20_000;

/// The tool whose mark a name in `dir` is.
fn mark(dir: &Path, name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        ".stfolder" => Some("Syncthing"),
        // A file in the synced folder. A folder of this name in the home folder is the app's own settings (Linux).
        ".dropbox" if dir.join(name).is_file() => Some("Dropbox"),
        ".dropbox.cache" => Some("Dropbox"),
        ".nextcloudsync.log" | ".owncloudsync.log" => Some("Nextcloud"),
        ".sync" if dir.join(name).join("ID").is_file() => Some("Resilio Sync"),
        _ if lower.ends_with(".db")
            && (lower.starts_with(".sync_") || lower.starts_with("._sync_")) =>
        {
            Some("Nextcloud")
        }
        _ => None,
    }
}

/// The marks in `dir`, and the folders in it.
fn look(
    dir: &Path,
    found: &mut BTreeSet<&'static str>,
    left: &mut usize,
) -> Vec<std::path::PathBuf> {
    let mut folders = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return folders;
    };
    for entry in entries.flatten() {
        if *left == 0 {
            break;
        }
        *left -= 1;
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(tool) = mark(dir, &name) {
            found.insert(tool);
        } else if entry.file_type().is_ok_and(|t| t.is_dir()) {
            folders.push(entry.path());
        }
    }
    folders
}

/// The tools which keep `root`, a folder above it or a folder inside it. `onedrive`: the folders OneDrive syncs
/// (Windows names them in the environment).
pub(crate) fn other_tools(root: &Path, onedrive: &[std::path::PathBuf]) -> Vec<&'static str> {
    let mut found = BTreeSet::new();
    let mut left = MOST_ENTRIES;
    let mut level = look(root, &mut found, &mut left);
    for _ in 1..DEPTH {
        level = level
            .iter()
            .flat_map(|dir| look(dir, &mut found, &mut left))
            .collect();
    }
    for above in root.ancestors().skip(1) {
        let mut left = MOST_ENTRIES;
        look(above, &mut found, &mut left);
    }
    if onedrive.iter().any(|dir| root.starts_with(dir)) {
        found.insert("OneDrive");
    }
    found.into_iter().collect()
}

pub(crate) fn onedrive_folders() -> Vec<std::path::PathBuf> {
    if !cfg!(windows) {
        return Vec::new();
    }
    ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
        .iter()
        .filter_map(std::env::var_os)
        .filter(|dir| !dir.is_empty())
        .map(Into::into)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marks_of_other_tools_are_found_here_above_and_below() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("outer").join("notes");
        fs::create_dir_all(root.join("a").join("b")).unwrap();
        assert!(other_tools(&root, &[]).is_empty());

        fs::create_dir(root.join("a").join("b").join(".stfolder")).unwrap();
        assert_eq!(other_tools(&root, &[]), ["Syncthing"]);
        fs::remove_dir(root.join("a").join("b").join(".stfolder")).unwrap();

        // Dropbox's settings above the folder are not its mark; the file in a synced folder is
        fs::create_dir(dir.path().join(".dropbox")).unwrap();
        assert!(other_tools(&root, &[]).is_empty());
        fs::write(dir.path().join("outer").join(".dropbox"), "").unwrap();
        assert_eq!(other_tools(&root, &[]), ["Dropbox"]);
        fs::remove_file(dir.path().join("outer").join(".dropbox")).unwrap();

        fs::create_dir(dir.path().join("outer").join(".stfolder")).unwrap();
        fs::write(root.join("._sync_0123.db"), "").unwrap();
        assert_eq!(other_tools(&root, &[]), ["Nextcloud", "Syncthing"]);

        assert_eq!(
            other_tools(&root, &[dir.path().to_path_buf()]),
            ["Nextcloud", "OneDrive", "Syncthing"]
        );
    }
}
