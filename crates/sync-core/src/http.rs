//! [`Remote`] over HTTP.

use std::io::{Read, Write};
use std::time::Duration;

use pinohub_sync_protocol::api::{
    self, code, ChangeDetail, ChangeList, ChangesQuery, ChangesResponse, CommitRequest,
    CommitResponse, ConflictList, CreateFolder, DeviceReport, ErrorBody, FolderList, JournalQuery,
    MissingRequest, MissingResponse, PendingRequest, ResolveRequest, RestoreRequest, RevertRequest,
    RevertResponse, ShareEntries, UpdateFolder, VersionList,
};
use pinohub_sync_protocol::{Conflict, Entry, FolderInfo, ShareEntry, ShareSummary, Version};
use reqwest::blocking::{Body, Client, RequestBuilder, Response};
use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;

use crate::remote::{JournalPart, Remote, RemoteError, RemoteResult};

/// For a request without content.
const TIMEOUT: Duration = Duration::from_secs(120);
/// Added to a commit's time for each of its operations: the first one of a large folder has tens
/// of thousands.
const TIME_PER_OPERATION: Duration = Duration::from_millis(50);
/// The slowest transfer of content which is waited for.
const SLOWEST_BYTES_PER_SECOND: u64 = 64 * 1024;
/// For a download, whose size is not known here.
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(6 * 60 * 60);
/// For taking changes back, which writes as many files of the share as they had.
const REVERT_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// The server's sync API. The host gives the client: the proxy of the tailnet, the TLS roots and
/// the headers it needs. A blocking client: it must not be used from within an async runtime.
pub struct HttpRemote {
    base: String,
    device: String,
    client: Client,
}

fn offline(e: reqwest::Error) -> RemoteError {
    RemoteError::Offline(e.to_string())
}

fn refused(status: StatusCode, body: &[u8]) -> RemoteError {
    let body = serde_json::from_slice::<ErrorBody>(body).unwrap_or(ErrorBody {
        code: String::new(),
        message: String::from_utf8_lossy(body).chars().take(200).collect(),
    });
    match body.code.as_str() {
        code::FOLDER_NOT_FOUND => RemoteError::FolderNotFound,
        code::FOLDER_MISSING => RemoteError::FolderMissing,
        code::STORAGE_UNAVAILABLE => RemoteError::Unavailable(body.message),
        code::INSUFFICIENT_STORAGE => RemoteError::InsufficientStorage,
        code::HASH_MISMATCH => RemoteError::HashMismatch,
        code::NOT_FOUND => RemoteError::NotFound,
        code::STALE => RemoteError::Stale,
        code::UPGRADE_REQUIRED => RemoteError::UpgradeRequired,
        _ => RemoteError::Api {
            status: status.as_u16(),
            code: body.code,
            message: body.message,
        },
    }
}

fn send(request: RequestBuilder) -> RemoteResult<Response> {
    let response = request.send().map_err(offline)?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    Err(refused(status, &response.bytes().map_err(offline)?))
}

fn json<T: DeserializeOwned>(request: RequestBuilder) -> RemoteResult<T> {
    let bytes = send(request)?.bytes().map_err(offline)?;
    serde_json::from_slice(&bytes).map_err(|e| RemoteError::Api {
        status: 200,
        code: "bad_response".into(),
        message: e.to_string(),
    })
}

fn journal_part(request: RequestBuilder) -> RemoteResult<JournalPart> {
    let response = send(request)?;
    let from = response
        .headers()
        .get(api::JOURNAL_FROM_HEADER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| RemoteError::Api {
            status: 200,
            code: "bad_response".into(),
            message: "the answer does not say where the lines begin".into(),
        })?;
    let bytes = response.bytes().map_err(offline)?.to_vec();
    Ok(JournalPart { from, bytes })
}

impl HttpRemote {
    /// `server`: the server's address (`http://host:8100`); `device`: pinohub's device id.
    pub fn new(server: &str, device: impl Into<String>, client: Client) -> Self {
        Self::at(api::BASE, server, device, client)
    }

    /// The API of 「アプリの設定」, in the user's own storage of the server.
    pub fn app_settings(server: &str, device: impl Into<String>, client: Client) -> Self {
        Self::at(api::APP_SETTINGS_BASE, server, device, client)
    }

    fn at(base: &str, server: &str, device: impl Into<String>, client: Client) -> Self {
        Self {
            base: format!("{}{base}", server.trim_end_matches('/')),
            device: device.into(),
            client,
        }
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.client
            .request(method, format!("{}{path}", self.base))
            .header(api::DEVICE_HEADER, &self.device)
            .header(api::PROTOCOL_HEADER, api::PROTOCOL_VERSION.to_string())
            .header(api::CONDITIONS_HEADER, "1")
            .timeout(TIMEOUT)
    }

    fn folder(&self, method: Method, folder: &str, rest: &str) -> RequestBuilder {
        self.request(method, &format!("/folders/{folder}{rest}"))
    }
}

impl Remote for HttpRemote {
    fn folders(&self) -> RemoteResult<Vec<FolderInfo>> {
        Ok(json::<FolderList>(self.request(Method::GET, "/folders"))?.folders)
    }

    fn removed_folders(&self) -> RemoteResult<Vec<String>> {
        Ok(json::<FolderList>(self.request(Method::GET, "/folders"))?.removed)
    }

    fn create_folder(&self, request: &CreateFolder) -> RemoteResult<FolderInfo> {
        json(self.request(Method::POST, "/folders").json(request))
    }

    fn update_folder(&self, folder: &str, request: &UpdateFolder) -> RemoteResult<FolderInfo> {
        json(self.folder(Method::PATCH, folder, "").json(request))
    }

    fn delete_folder(&self, folder: &str) -> RemoteResult<()> {
        send(self.folder(Method::DELETE, folder, "")).map(drop)
    }

    fn changes(&self, folder: &str, query: &ChangesQuery) -> RemoteResult<ChangesResponse> {
        json(self.folder(Method::GET, folder, "/changes").query(query))
    }

    fn missing_content(&self, folder: &str, hashes: &[String]) -> RemoteResult<Vec<String>> {
        let request = MissingRequest {
            hashes: hashes.to_vec(),
        };
        let response: MissingResponse = json(
            self.folder(Method::POST, folder, "/content/missing")
                .json(&request),
        )?;
        Ok(response.missing)
    }

    fn upload(
        &self,
        folder: &str,
        hash: &str,
        size: u64,
        content: Box<dyn Read + Send>,
    ) -> RemoteResult<()> {
        let timeout = TIMEOUT + Duration::from_secs(size / SLOWEST_BYTES_PER_SECOND);
        send(
            self.folder(Method::PUT, folder, &format!("/content/{hash}"))
                .timeout(timeout)
                .body(Body::sized(content, size)),
        )
        .map(drop)
    }

    fn download(&self, folder: &str, hash: &str, into: &mut dyn Write) -> RemoteResult<()> {
        let mut response = send(
            self.folder(Method::GET, folder, &format!("/content/{hash}"))
                .timeout(DOWNLOAD_TIMEOUT),
        )?;
        response.copy_to(into).map(drop).map_err(offline)
    }

    fn journal(&self, folder: &str, query: &JournalQuery) -> RemoteResult<JournalPart> {
        journal_part(
            self.folder(Method::GET, folder, "/journal")
                .query(query)
                .timeout(DOWNLOAD_TIMEOUT),
        )
    }

    fn append_journal(
        &self,
        folder: &str,
        query: &JournalQuery,
        lines: Vec<u8>,
    ) -> RemoteResult<JournalPart> {
        journal_part(
            self.folder(Method::POST, folder, "/journal")
                .query(query)
                .timeout(DOWNLOAD_TIMEOUT)
                .body(lines),
        )
    }

    fn commit(&self, folder: &str, request: &CommitRequest) -> RemoteResult<CommitResponse> {
        let operations = u32::try_from(request.ops.len()).unwrap_or(u32::MAX);
        json(
            self.folder(Method::POST, folder, "/commit")
                .timeout(TIMEOUT.saturating_add(TIME_PER_OPERATION.saturating_mul(operations)))
                .json(request),
        )
    }

    fn conflicts(&self, folder: &str) -> RemoteResult<Vec<Conflict>> {
        Ok(json::<ConflictList>(self.folder(Method::GET, folder, "/conflicts"))?.conflicts)
    }

    fn resolve(&self, folder: &str, conflict: &str, request: &ResolveRequest) -> RemoteResult<()> {
        let path = format!("/conflicts/{conflict}/resolve");
        send(self.folder(Method::POST, folder, &path).json(request)).map(drop)
    }

    fn versions(&self, folder: &str, path: &str) -> RemoteResult<Vec<Version>> {
        let mut all = Vec::new();
        let mut before: Option<String> = None;
        loop {
            let page = self.versions_page(folder, path, before.as_deref())?;
            all.extend(page.versions);
            match page.next {
                None => return Ok(all),
                Some(next) if before.as_ref() != Some(&next) => before = Some(next),
                Some(_) => {
                    return Err(RemoteError::Api {
                        status: 200,
                        code: "bad_response".into(),
                        message: "the list of versions does not advance".into(),
                    })
                }
            }
        }
    }

    fn versions_page(
        &self,
        folder: &str,
        path: &str,
        before: Option<&str>,
    ) -> RemoteResult<VersionList> {
        let mut query = vec![("path", path)];
        if let Some(before) = before {
            query.push(("before", before));
        }
        json(self.folder(Method::GET, folder, "/versions").query(&query))
    }

    fn share_summary(&self, path: &str) -> RemoteResult<ShareSummary> {
        json(self.request(Method::GET, "/share").query(&[("path", path)]))
    }

    fn share_entries(&self, path: &str) -> RemoteResult<Vec<ShareEntry>> {
        let request = self
            .request(Method::GET, "/share/entries")
            .query(&[("path", path)]);
        Ok(json::<ShareEntries>(request)?.entries)
    }

    fn history(&self, folder: &str, before: Option<&str>) -> RemoteResult<ChangeList> {
        let query: Vec<_> = before.map(|b| ("before", b)).into_iter().collect();
        json(self.folder(Method::GET, folder, "/history").query(&query))
    }

    fn change(
        &self,
        folder: &str,
        change: &str,
        after: Option<&str>,
    ) -> RemoteResult<ChangeDetail> {
        let query: Vec<_> = after.map(|a| ("after", a)).into_iter().collect();
        let path = format!("/history/{change}");
        json(self.folder(Method::GET, folder, &path).query(&query))
    }

    fn revert_change(
        &self,
        folder: &str,
        change: &str,
        request: &RevertRequest,
    ) -> RemoteResult<RevertResponse> {
        let path = format!("/history/{change}/revert");
        json(
            self.folder(Method::POST, folder, &path)
                .timeout(REVERT_TIMEOUT)
                .json(request),
        )
    }

    fn report_device(&self, folder: &str, report: &DeviceReport) -> RemoteResult<()> {
        send(self.folder(Method::PUT, folder, "/devices/me").json(report)).map(drop)
    }

    fn leave_folder(&self, folder: &str) -> RemoteResult<()> {
        send(self.folder(Method::DELETE, folder, "/devices/me")).map(drop)
    }

    fn device_id(&self) -> String {
        self.device.clone()
    }

    fn restore(&self, folder: &str, request: &RestoreRequest) -> RemoteResult<Entry> {
        json(self.folder(Method::POST, folder, "/restore").json(request))
    }

    fn pending(&self, folder: &str, request: &PendingRequest) -> RemoteResult<()> {
        send(self.folder(Method::POST, folder, "/pending").json(request)).map(drop)
    }
}
