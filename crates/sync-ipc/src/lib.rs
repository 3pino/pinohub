//! What `3pino-works sync` asks the running Pinohub, and how: the CLI only shows and asks, and everything is done by
//! the sync of the app, as for its screen. One connection of a local endpoint, which only the same user can open
//! (`dev_ipc::local`), carries one request line and one response line (JSON).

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
/// How long the app waits for the request after a connection.
const REQUEST_WAIT: Duration = Duration::from_secs(10);
/// Windows: also when Pinohub was started as administrator, the commands of the same user reach it.
const OPTIONS: Options = Options {
    across_elevation: true,
};

/// Whose content is taken where this device's and the other side's differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Differ {
    /// The share's (the server's).
    Download,
    /// This device's.
    Upload,
}

/// One side of a changed file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Content {
    pub hash: String,
    pub size: u64,
}

/// A change of the list of what a folder leaves out, written as on the screen (`this:`, `android:` among them).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExcludeEdit {
    Add {
        lines: Vec<String>,
    },
    Remove {
        lines: Vec<String>,
    },
    /// The whole list.
    Set {
        lines: Vec<String>,
    },
    /// The list a folder starts with.
    Reset,
}

/// A call of the sync, by the folder's id where there is one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// This device's folders, and with `server` what the server says of all of them.
    List {
        server: bool,
    },
    /// Where a folder of the server is downloaded to unless another place is named.
    DefaultFolder {
        name: String,
    },
    /// What adding `root` as the folder `path` of the share would do. `exclude`: lines added to the list.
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
    /// The files of the change which waits.
    Affected {
        id: String,
        token: String,
    },
    /// 「反映」.
    Approve {
        id: String,
        token: String,
    },
    /// 「元に戻す」.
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
    /// The files of an entry of the history.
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
    /// Takes back what an entry changed; `preview`: only counts it.
    TakeBack {
        id: String,
        change: String,
        mode: RevertMode,
        path: Option<String>,
        preview: bool,
    },
    /// The files by when they last changed, to reach the versions of each.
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

/// Where the running Pinohub listens.
pub fn endpoint() -> Result<Endpoint, DevError> {
    local::endpoint(APP_ID, CHANNEL)
}

/// Listens at `endpoint` (call it inside a tokio runtime) and answers each request with `answer`.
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

/// Why a request was not answered.
#[derive(Debug)]
pub enum CallError {
    /// Nothing listens: Pinohub is not running.
    NotRunning,
    /// It could not be reached, or gave no answer.
    NoAnswer(io::Error),
}

/// Sends one request and waits for its answer, however long the app works on it.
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
