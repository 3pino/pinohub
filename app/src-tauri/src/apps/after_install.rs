//! An app's own step after it was installed or updated (`Entry::after_install`): its installed program, run with
//! Pinohub's rights (the user's, never pkexec or UAC). It never makes the install fail: at most the screen says what
//! is left to restart.

use super::{catalog::Entry, platform};
use serde::Serialize;
use std::{
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

/// What is left to the user after an install (`installNoticeText` in lib/apps.ts).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)] // each OS says only its own
pub enum Notice {
    RestartFcitx5,
    RestartInputApps,
}

/// How long the step is waited for. It is not stopped after that: it may be in the middle of switching KWin's virtual
/// keyboard off and on.
const WAIT: Duration = Duration::from_secs(60);

/// Whether something is left to the user: not when the step did it (0), nor when the installed version does not have
/// the step (2, its usage error: a version from before it).
fn left_to_do(code: Option<i32>) -> bool {
    !matches!(code, Some(0 | 2))
}

/// Runs `command` to its end, waiting at most `limit` (after that it goes on by itself, and a thread collects it):
/// its exit code and what it wrote to standard error.
fn finish(command: &mut Command, limit: Duration) -> Result<(Option<i32>, String), String> {
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(child.wait_with_output());
    });
    let out = receive
        .recv_timeout(limit)
        .map_err(|_| "no end in time".to_string())?
        .map_err(|e| e.to_string())?;
    let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Ok((out.status.code(), said))
}

/// The step of `entry`, after it was installed (`was_installed`: over an installed version).
pub fn run(entry: &Entry, was_installed: bool) -> Option<Notice> {
    let action = entry.after_install?;
    let ended = match platform::after_install_command(entry) {
        Some(mut command) => finish(command.args(action.args()), WAIT),
        None => Err("the installed program was not found".into()),
    };
    let code = match ended {
        Ok((code, said)) => {
            crate::diag::info(
                "apps",
                &format!("after installing {}: exit {code:?} {said}", entry.id),
            );
            code
        }
        Err(error) => {
            crate::diag::warn("apps", &format!("after installing {}: {error}", entry.id));
            None
        }
    };
    if left_to_do(code) {
        platform::restart_notice(action, was_installed)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        #[cfg(unix)]
        let (program, flag) = ("sh", "-c");
        #[cfg(windows)]
        let (program, flag) = ("cmd", "/C");
        let mut command = Command::new(program);
        command.args([flag, script]);
        command
    }

    #[test]
    fn something_is_left_unless_the_step_did_it_or_the_version_has_none() {
        assert!(!left_to_do(Some(0)));
        // An older version answers with its usage error: nothing was asked of the user before either
        assert!(!left_to_do(Some(2)));
        assert!(left_to_do(Some(3)));
        assert!(left_to_do(Some(1)));
        // Not started, not ended in time, or ended by a signal
        assert!(left_to_do(None));
    }

    #[test]
    fn the_end_of_the_step_is_read() {
        let (code, said) = finish(&mut shell("echo by hand>&2&& exit 3"), WAIT).unwrap();
        assert_eq!(code, Some(3));
        assert_eq!(said, "by hand");
        assert!(finish(&mut Command::new("pinohub-no-such-program"), WAIT).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_step_that_does_not_end_in_time_is_left_running() {
        let error = finish(&mut shell("sleep 1"), Duration::from_millis(50)).unwrap_err();
        assert_eq!(error, "no end in time");
    }
}
