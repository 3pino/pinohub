//! Which versions are this device's own: by the device's id, and by its name where the server gives no id.

use std::sync::Arc;

use pinohub_sync_core::testing::{HttpMemoryServer, Rig, Wrapped};
use pinohub_sync_protocol::{ConflictPolicy, FolderSettings};

/// The answer to a send is lost, then the device goes on editing and deleting. Returns the number of
/// conflicts and whether the deleted file came back.
fn after_a_lost_answer(strip_ids: bool) -> (usize, bool) {
    let settings = FolderSettings {
        conflict: ConflictPolicy::Manual,
        ..FolderSettings::default()
    };
    let rig = Rig::with(HttpMemoryServer::start(), settings);
    let mut a = rig.device("a");
    let inner = a.remote.clone();
    let server = |lose_answers: bool| {
        let mut wrapped = Wrapped::new(inner.clone());
        wrapped.strip_ids = strip_ids;
        wrapped.lose_answers = lose_answers;
        Arc::new(wrapped)
    };
    a.remote = server(false);
    a.reopen();
    a.write("n.md", "1");
    a.write("d.md", "1");
    a.sync_ok();

    a.remote = server(true);
    a.reopen();
    a.write("n.md", "2");
    a.write("d.md", "2");
    let _ = a.sync();

    a.remote = server(false);
    a.reopen();
    a.write("n.md", "3");
    a.remove("d.md");
    a.sync();
    a.sync();
    (rig.conflicts().len(), a.exists("d.md"))
}

/// A server of before the ids (v0.3.18) makes no conflict of the device's own sends either.
#[test]
fn own_sends_are_known_with_and_without_ids() {
    assert_eq!(after_a_lost_answer(false), (0, false), "with ids");
    assert_eq!(after_a_lost_answer(true), (0, false), "without ids");
}
