//! One connection of a local endpoint, which only the same user can open (`dev_ipc::local`), carries one request line
//! and one response line (JSON).

use std::future::Future;
use std::io;
use std::sync::Arc;
use std::time::Duration;

use dev_ipc::local::{self, Options};
use pinohub_sync_protocol::api::{Choice, RevertMode};
use pinohub_sync_protocol::ConflictPolicy;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::AsyncWriteExt;

pub use dev_ipc::local::{Endpoint, Server};
pub use dev_ipc::DevError;
pub use pinohub_sync_protocol as protocol;

const APP_ID: &str = "pinohub";
const CHANNEL: &str = "sync";
/// The longest line of either side: all files of a large folder are listed in one.
const MAX_LINE: usize = 64 * 1024 * 1024;
const REQUEST_WAIT: Duration = Duration::from_secs(10);
/// Windows: also when Pinohub was started as administrator, the commands of the same user reach it.
const OPTIONS: Options = Options {
    across_elevation: true,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Differ {
    Download,
    Upload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Content {
    pub hash: String,
    pub size: u64,
}

/// Lines as in the folder's list, with `this:`, `android:` and other conditions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExcludeEdit {
    Add {
        lines: Vec<String>,
    },
    Remove {
        lines: Vec<String>,
    },
    Set {
        lines: Vec<String>,
    },
    Reset,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    List {
        server: bool,
    },
    /// Where a folder of the server is downloaded to unless another place is named.
    DefaultFolder {
        name: String,
    },
    /// Changes nothing. `exclude`: lines added to the list.
    Check {
        root: String,
        path: String,
        exclude: Vec<String>,
    },
    /// `all`, `here` and `if_empty` as [`Request::Check`] answered. What it registered on the server and did not add
    /// is unregistered.
    Add {
        root: String,
        path: String,
        all: Option<Vec<String>>,
        here: Vec<String>,
        if_empty: bool,
        choice: Option<Differ>,
    },
    AppSettingsCheck,
    AppSettingsStart {
        choice: Option<Differ>,
    },
    /// A cycle of one folder or of all, answered when it has ended.
    Now {
        id: Option<String>,
    },
    SetPaused {
        id: String,
        paused: bool,
    },
    SetPolicy {
        id: String,
        policy: ConflictPolicy,
    },
    Affected {
        id: String,
        token: String,
    },
    Approve {
        id: String,
        token: String,
    },
    Revert {
        id: String,
        token: String,
    },
    /// `all`: for all devices.
    Remove {
        id: String,
        all: bool,
    },
    /// How many files the folder leaves out.
    Excluded {
        id: String,
    },
    Excludes {
        id: String,
    },
    EditExcludes {
        id: String,
        edit: ExcludeEdit,
    },
    Problems {
        id: String,
    },
    Conflicts {
        id: String,
    },
    Conflict {
        id: String,
        conflict: String,
    },
    Resolve {
        id: String,
        conflict: String,
        choice: Choice,
        current_version: Option<String>,
    },
    History {
        id: String,
        before: Option<String>,
    },
    Change {
        id: String,
        change: String,
        after: Option<String>,
    },
    Compare {
        id: String,
        path: String,
        before: Option<Content>,
        after: Option<Content>,
    },
    /// `preview`: only counts.
    TakeBack {
        id: String,
        change: String,
        mode: RevertMode,
        path: Option<String>,
        preview: bool,
    },
    /// The last changed first.
    Files {
        id: String,
    },
    Versions {
        id: String,
        path: String,
        before: Option<String>,
    },
    Restore {
        id: String,
        path: String,
        version: String,
        current_version: Option<String>,
    },
}

/// The values are those the screen is given. The error is the one it shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Response {
    Ok(Value),
    Error(String),
}

pub fn endpoint() -> Result<Endpoint, DevError> {
    local::endpoint(APP_ID, CHANNEL)
}

/// Call inside a tokio runtime.
pub fn serve<F, Fut>(endpoint: Endpoint, answer: F) -> Result<Server, DevError>
where
    F: Fn(Request) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Response> + Send + 'static,
{
    let answer = Arc::new(answer);
    Server::bind(endpoint, OPTIONS, move |mut stream, _stopped| {
        let answer = answer.clone();
        async move {
            let read = local::read_line(&mut stream, MAX_LINE);
            let Ok(Ok(Some(line))) = tokio::time::timeout(REQUEST_WAIT, read).await else {
                return;
            };
            let response = match serde_json::from_slice::<Request>(&line) {
                Ok(request) => answer(request).await,
                Err(_) => Response::Error("the running Pinohub does not support this".to_owned()),
            };
            if write_line(&mut stream, &response).await.is_ok() {
                local::drain(&mut stream).await;
            }
        }
    })
}

#[derive(Debug)]
pub enum CallError {
    NotRunning,
    /// It could not be reached, or gave no answer.
    NoAnswer(io::Error),
}

/// Waits for the answer however long the app works on the request.
pub async fn call(endpoint: &Endpoint, request: &Request) -> Result<Response, CallError> {
    let mut stream = local::connect(endpoint, OPTIONS).await.map_err(|e| {
        if local::is_not_running(&e) {
            CallError::NotRunning
        } else {
            CallError::NoAnswer(e)
        }
    })?;
    write_line(&mut stream, request)
        .await
        .map_err(CallError::NoAnswer)?;
    let line = local::read_line(&mut stream, MAX_LINE)
        .await
        .map_err(CallError::NoAnswer)?
        .ok_or_else(|| CallError::NoAnswer(io::ErrorKind::UnexpectedEof.into()))?;
    serde_json::from_slice(&line).map_err(|e| CallError::NoAnswer(e.into()))
}

async fn write_line<W, T>(writer: &mut W, value: &T) -> io::Result<()>
where
    W: AsyncWriteExt + Unpin,
    T: Serialize,
{
    let mut line = serde_json::to_vec(value)?;
    line.push(b'\n');
    writer.write_all(&line).await?;
    writer.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_endpoint(dir: &tempfile::TempDir) -> Endpoint {
        #[cfg(unix)]
        return Endpoint::from_path(dir.path().join("app").join("sync.sock"));
        #[cfg(windows)]
        {
            let _ = dir;
            Endpoint::from_pipe_name(format!(
                r"\\.\pipe\3pino-works-pinohub-sync-test-{}",
                dev_ipc::new_secret().unwrap()
            ))
        }
    }

    #[tokio::test]
    async fn a_request_is_answered_and_a_missing_app_is_told() {
        let dir = tempfile::tempdir().unwrap();
        let endpoint = test_endpoint(&dir);
        let list = Request::List { server: false };
        assert!(matches!(
            call(&endpoint, &list).await,
            Err(CallError::NotRunning)
        ));

        let _server = serve(endpoint.clone(), |request| async move {
            match request {
                Request::Now { id } => Response::Ok(serde_json::json!({ "id": id })),
                _ => Response::Error("いいえ".to_owned()),
            }
        })
        .unwrap();
        let asked = Request::Now {
            id: Some("改行\nのある名前".to_owned()),
        };
        assert_eq!(
            call(&endpoint, &asked).await.unwrap(),
            Response::Ok(serde_json::json!({ "id": "改行\nのある名前" }))
        );
        assert_eq!(
            call(&endpoint, &list).await.unwrap(),
            Response::Error("いいえ".to_owned())
        );
    }

    #[test]
    fn requests_keep_their_values() {
        for request in [
            Request::Resolve {
                id: "f".into(),
                conflict: "c".into(),
                choice: Choice::Both,
                current_version: None,
            },
            Request::SetPolicy {
                id: "f".into(),
                policy: ConflictPolicy::Latest,
            },
            Request::TakeBack {
                id: "f".into(),
                change: "c".into(),
                mode: RevertMode::Point,
                path: None,
                preview: true,
            },
            Request::EditExcludes {
                id: "f".into(),
                edit: ExcludeEdit::Set {
                    lines: vec!["this:".into(), "  a/".into()],
                },
            },
        ] {
            let line = serde_json::to_vec(&request).unwrap();
            assert_eq!(serde_json::from_slice::<Request>(&line).unwrap(), request);
        }
    }
}
