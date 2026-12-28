//! A sign-out of Windows, as Pinohub gets it: once Windows asked whether the session may end, nothing of Pinohub starts
//! a process (it would not start, and Windows' dialog would hold up the sign-out).

use std::process::Command;
use std::time::Duration;
use tauri_kit::session_end::{self, test};

/// Run by the test below, in a process of its own: what is told of the session stays in the process.
#[test]
#[ignore = "a child of the test below"]
fn after_windows_asks() {
    session_end::watch();
    let started = test::Started::watch();
    assert!(test::query().iter().all(|&answer| answer != 0));
    let before = started.total();

    // The name of this PC is asked of the OS's Tailscale at once
    tauri::async_runtime::spawn(crate::device_name::follow_os_tailscale());
    crate::tunnel::everything_that_starts_a_process();
    crate::display::everything_that_starts_a_process();
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(started.total(), before);
}

#[test]
fn a_sign_out_starts_no_process() {
    let dir = std::env::temp_dir().join(format!("pinohub-sign-out-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "session_end_test::after_windows_asks",
            "--ignored",
            "--nocapture",
        ])
        .env("PINOHUB_CONFIG_DIR", &dir)
        // A core that would count if it were started
        .env("PINOHUB_CORE", std::env::var_os("ComSpec").unwrap())
        .env_remove("PINOHUB_OS_TAILSCALE")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        out.status.success() && said.contains("1 passed"),
        "{said}{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
