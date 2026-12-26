//! `.pino-sync/folder.json` in a synchronised folder: which sync folder it is. Without it, or with
//! another id, nothing is synchronised, so that an unmounted disk or a replaced folder is never
//! taken as deletions. It is written when the folder is added, and never made again.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use pinohub_sync_protocol::path::MARKER_DIR;
use serde::{Deserialize, Serialize};

use crate::fsutil;

const FILE: &str = "folder.json";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Marker {
    version: u32,
    folder_id: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum MarkerState {
    Ok,
    /// The folder, `.pino-sync` or the marker is not there.
    Missing,
    /// The marker of another sync folder, or unreadable.
    Other,
}

pub(crate) fn dir(root: &Path) -> PathBuf {
    root.join(MARKER_DIR)
}

/// The folder id of the marker, if there is one which can be read.
pub(crate) fn read(root: &Path) -> io::Result<Option<Option<String>>> {
    let holder = dir(root);
    let file = holder.join(FILE);
    for (path, want_dir) in [(&holder, true), (&file, false)] {
        match fs::symlink_metadata(path) {
            // a link would lead the trash and the temporary files somewhere else
            Ok(meta) if meta.is_dir() == want_dir && !meta.file_type().is_symlink() => {}
            Ok(_) => return Ok(Some(None)),
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound) => return Ok(None),
            Err(e) if matches!(e.kind(), io::ErrorKind::NotADirectory) => return Ok(Some(None)),
            Err(e) => return Err(e),
        }
    }
    let marker = fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Marker>(&bytes).ok());
    Ok(Some(marker.map(|m| m.folder_id)))
}

pub(crate) fn check(root: &Path, folder_id: &str) -> MarkerState {
    if !fs::metadata(root).is_ok_and(|m| m.is_dir()) {
        return MarkerState::Missing;
    }
    match read(root) {
        Ok(Some(Some(id))) if id == folder_id => MarkerState::Ok,
        Ok(None) => MarkerState::Missing,
        _ => MarkerState::Other,
    }
}

/// Writes the marker of a folder which is being added. Fails on another folder's marker.
pub(crate) fn write(root: &Path, folder_id: &str) -> io::Result<()> {
    match read(root)? {
        None => {}
        Some(Some(id)) if id == folder_id => return Ok(()),
        Some(_) => return Err(io::Error::from(io::ErrorKind::AlreadyExists)),
    }
    let holder = dir(root);
    match fs::create_dir(&holder) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && holder.is_dir() => {}
        Err(e) => return Err(e),
    }
    let tmp = holder.join(format!("{FILE}.{}", fsutil::unique()));
    let mut file = fs::File::create_new(&tmp)?;
    let marker = Marker {
        version: 1,
        folder_id: folder_id.to_owned(),
    };
    file.write_all(&serde_json::to_vec(&marker)?)?;
    file.sync_all()?;
    drop(file);
    fsutil::rename_no_replace(&tmp, &holder.join(FILE))?;
    fsutil::sync_dir(&holder);
    Ok(())
}

pub(crate) fn remove(root: &Path) -> io::Result<()> {
    match fs::remove_file(dir(root).join(FILE)) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}
