//! Kakiume's learning ([`pinohub_sync_protocol::app_settings::JOURNALS`]) is not synchronised as files are: a device
//! sends the lines it added, and appends those it lacks to the end of its own file, which the IME writes at the same
//! time. Nothing of the file is ever rewritten, and what is in it is what the user typed: none of it is logged or
//! reported.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

use pinohub_sync_protocol::api::{JournalQuery, MAX_COMMIT_BYTES};
use pinohub_sync_protocol::lines;
use serde::{Deserialize, Serialize};

use super::{Engine, ServerSide, Status, Stop, SyncReport};
use crate::app_settings;
use crate::fsutil::join_rel;
use crate::scan::{Problem, ProblemKind};
use crate::Step;

/// How far a journal of this device and of the server were taken. Each with the hash of the line which ends there: a
/// file which was made anew, or a server which went back, does not have it.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Taken {
    server: u64,
    server_line: String,
    /// What of this device's file the server has.
    here: u64,
    here_line: String,
}

fn read(file: &Path) -> io::Result<Vec<u8>> {
    match fs::read(file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        read => read,
    }
}

impl Engine {
    /// Joins the journals of the apps which are synchronised here with the server's.
    pub(super) fn sync_journals(
        &self,
        server: &ServerSide,
        report: &mut SyncReport,
    ) -> Result<(), Stop> {
        if !self.config.app_settings {
            return Ok(());
        }
        let journals =
            app_settings::journals(&self.config.apps, &self.config.root, &server.folder.apps);
        for path in journals {
            self.check_interrupt()?;
            let file = join_rel(&self.config.root, path);
            let failed = |e: io::Error| Problem {
                path: (*path).to_owned(),
                kind: ProblemKind::Failed(e.to_string()),
            };
            match read(&file) {
                Ok(here) => {
                    if let Err(e) = self.sync_journal(path, &file, &here)? {
                        report.problems.push(failed(e));
                    }
                }
                Err(e) => report.problems.push(failed(e)),
            }
        }
        Ok(())
    }

    /// The inner error: this device's file cannot be written.
    fn sync_journal(
        &self,
        path: &str,
        file: &Path,
        contents: &[u8],
    ) -> Result<io::Result<()>, Stop> {
        let key = format!("journal:{path}");
        // a line without its end is still being written
        let here = lines::whole(contents);
        let mut taken: Taken = self.db.meta_json(&key)?.unwrap_or_default();
        // What was read is not in the file any more, as when it was removed: the server's is taken from the start.
        if lines::resume(here, taken.here, &taken.here_line) != taken.here {
            taken = Taken::default();
        }
        let mut incoming = Vec::new();
        let mut unsent = &here[taken.here as usize..];
        let mut again = false;
        loop {
            let (part, rest) = lines::part(unsent, MAX_COMMIT_BYTES);
            let query = JournalQuery {
                path: path.to_owned(),
                from: taken.server,
                last: taken.server_line.clone(),
            };
            let folder = &self.config.folder_id;
            let answer = if part.is_empty() {
                self.remote.journal(folder, &query)?
            } else {
                self.remote.append_journal(folder, &query, part.to_vec())?
            };
            if answer.from != taken.server {
                // The server went back to an older copy: it may lack what was sent before.
                if again {
                    let message = "the server does not keep its journal".to_owned();
                    return Err(Stop::Status(Status::Failed(message)));
                }
                again = true;
                taken = Taken::default();
                incoming.clear();
                unsent = here;
                continue;
            }
            if !answer.bytes.is_empty() {
                taken.server += answer.bytes.len() as u64;
                taken.server_line = lines::last_line_hash(&answer.bytes);
                incoming.extend_from_slice(&answer.bytes);
            }
            unsent = rest;
            if unsent.is_empty() {
                break;
            }
            self.check_interrupt()?;
        }
        self.step(Step::Journal(path));
        taken.here = here.len() as u64;
        taken.here_line = lines::last_line_hash(here);
        match append(file, &incoming) {
            // Nothing else was written meanwhile: what was appended is the server's, and is not sent back.
            Ok(Some((before, added))) if before == here.len() as u64 => {
                if fs::metadata(file).is_ok_and(|m| m.len() == before + added.len() as u64) {
                    taken.here += added.len() as u64;
                    taken.here_line = lines::last_line_hash(&added);
                }
            }
            Ok(_) => {}
            Err(e) => return Ok(Err(e)),
        }
        self.db.set_meta_json(&key, &taken)?;
        Ok(Ok(()))
    }
}

/// Appends the lines of `incoming` which the file lacks, in one write. Returns how long it was and what was added.
fn append(file: &Path, incoming: &[u8]) -> io::Result<Option<(u64, Vec<u8>)>> {
    if incoming.is_empty() {
        return Ok(None);
    }
    // read again: the IME has written meanwhile
    let now = read(file)?;
    let added = lines::appended(&now, incoming);
    if added.is_empty() {
        return Ok(None);
    }
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut options = OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut to = options.open(file)?;
    to.write_all(&added)?;
    to.sync_data()?;
    Ok(Some((now.len() as u64, added)))
}
