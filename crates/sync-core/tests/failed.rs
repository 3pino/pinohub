//! What a report says of files which cannot be written.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use pinohub_sync_core::Status;
use pinohub_sync_core::testing::{HttpMemoryServer, Rig};

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("permissions");
}

#[test]
fn what_cannot_be_written_is_told_from_what_waits() {
    let rig = Rig::new(HttpMemoryServer::start());
    let (mut a, mut b) = (rig.device("a"), rig.device("b"));
    a.write("d/f", "v1");
    a.sync_ok();
    b.sync_ok();

    set_mode(&b.path("d"), 0o555);
    a.write("d/f", "v2");
    a.write("g", "new");
    a.sync_ok();
    for _ in 0..2 {
        let report = b.sync();
        assert_eq!(report.status, Status::Syncing, "{:?}", report.problems);
        assert_eq!((report.pending, report.failed), (1, 1));
    }
    assert_eq!(b.read("d/f").as_deref(), Some("v1"));
    assert_eq!(b.read("g").as_deref(), Some("new"));

    set_mode(&b.path("d"), 0o755);
    b.sync_ok();
    assert_eq!(b.read("d/f").as_deref(), Some("v2"));
}
