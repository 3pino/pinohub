//! Work that started while an update went on is asked about once more; the screen answers with
//! `answer_update_confirm`.

use super::running::AppWork;
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::ipc::Channel;
use tauri::AppHandle;

/// How long an answer is waited for. A closed window is noticed at once.
const WAIT: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Serialize)]
pub struct ConfirmRequest {
    request: u64,
    apps: Vec<AppWork>,
}

static NEXT: AtomicU64 = AtomicU64::new(1);
static WAITING: Mutex<BTreeMap<u64, mpsc::Sender<bool>>> = Mutex::new(BTreeMap::new());

fn waiting() -> std::sync::MutexGuard<'static, BTreeMap<u64, mpsc::Sender<bool>>> {
    WAITING.lock().unwrap_or_else(|e| e.into_inner())
}

pub fn answer(request: u64, ok: bool) {
    if let Some(answer) = waiting().remove(&request) {
        let _ = answer.send(ok);
    }
}

/// No answer is a no.
fn wait(
    send: impl FnOnce(u64) -> bool,
    asking: impl Fn() -> bool,
    limit: Duration,
    every: Duration,
) -> bool {
    let request = NEXT.fetch_add(1, Ordering::SeqCst);
    let (tx, rx) = mpsc::channel();
    waiting().insert(request, tx);
    let until = Instant::now() + limit;
    let mut ok = false;
    if send(request) {
        loop {
            match rx.recv_timeout(every) {
                Ok(answer) => {
                    ok = answer;
                    break;
                }
                Err(RecvTimeoutError::Timeout) if asking() && Instant::now() < until => {}
                Err(_) => break,
            }
        }
    }
    waiting().remove(&request);
    ok
}

pub struct Asker {
    pub channel: Channel<ConfirmRequest>,
    pub app: AppHandle,
    /// The window that asked (`tray::window_id`): once it is closed, nobody answers.
    pub window: Option<u32>,
}

impl Asker {
    /// Blocks until the user answers.
    pub fn ask(&self, apps: &[AppWork]) -> bool {
        wait(
            |request| {
                self.channel
                    .send(ConfirmRequest {
                        request,
                        apps: apps.to_vec(),
                    })
                    .is_ok()
            },
            || crate::tray::window_id(&self.app) == self.window,
            WAIT,
            Duration::from_millis(500),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: Duration = Duration::from_secs(60);
    const SOON: Duration = Duration::from_millis(5);

    #[test]
    fn the_answer_of_the_screen_is_taken() {
        for expected in [true, false] {
            let send = |request| {
                std::thread::spawn(move || answer(request, expected));
                true
            };
            assert_eq!(wait(send, || true, LONG, SOON), expected);
        }
    }

    #[test]
    fn no_answer_is_a_no() {
        assert!(!wait(|_| false, || true, LONG, SOON));
        assert!(!wait(|_| true, || false, LONG, SOON));
        assert!(!wait(|_| true, || true, SOON, SOON));
        // A late answer is not heard by anyone
        answer(0, true);
    }
}
