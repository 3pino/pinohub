//! The scenarios through the HTTP API, including processes which end at each step.

use pinohub_sync_core::testing::{HttpMemoryServer, Rig};

pinohub_sync_core::sync_scenarios!(HttpMemoryServer::start());

/// The server here serves short pages, so that the client's reading of them is exercised.
#[test]
fn long_version_lists_are_served_in_pages() {
    let rig = Rig::new(HttpMemoryServer::start());
    let mut a = rig.device("a");
    for i in 0..25 {
        a.write("n.md", &format!("version {i}"));
        a.sync_ok();
    }
    let remote = rig.remote();
    let page = remote
        .versions_page(&rig.folder, "n.md", None)
        .expect("the first page");
    assert!(page.next.is_some() && page.versions.len() < 25, "{page:?}");
    let all = remote.versions(&rig.folder, "n.md").expect("all");
    assert_eq!(all.len(), 25);
}
