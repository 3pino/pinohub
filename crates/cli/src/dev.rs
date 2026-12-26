//! `3pino-works dev <app>`: talks to a running 3pino Works desktop app over local IPC.

use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use dev_ipc::{
    default_endpoint, request_at, DevError, DevPayload, DevRequest, DomMode, DomResult, Endpoint,
    EvalResult, MobileAction, MobileResult, ScreenshotResult, DOM_TIMEOUT, MAX_EVAL_CODE_BYTES,
    WINDOW_TIMEOUT,
};
use serde::Serialize;

use crate::args::{
    DevAction, DevApp, DevArgs, EvalArgs, MobileArgs, ScreenshotArgs, Switch, SyncArgs,
};
use crate::output;
use crate::sync;

/// Added to the app's own timeouts, so that the app's answer arrives.
const MARGIN: Duration = Duration::from_secs(3);
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Debug)]
enum Error {
    Dev(DevError),
    Usage(String),
    Io(io::Error),
}

impl From<DevError> for Error {
    fn from(value: DevError) -> Self {
        Self::Dev(value)
    }
}
impl From<io::Error> for Error {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}

impl Error {
    fn exit_code(&self) -> u8 {
        match self {
            Self::Usage(_) => 2,
            Self::Io(_) => 1,
            Self::Dev(e) => match e.code() {
                "invalid_selector" | "invalid_request" => 2,
                "app_not_running" | "timeout" | "busy" => 3,
                _ => 1,
            },
        }
    }

    fn message(&self, app: DevApp) -> String {
        let name = app.display_name();
        let error = match self {
            Self::Usage(message) => return message.clone(),
            Self::Io(e) => return format!("読み書きできません: {e}"),
            Self::Dev(e) => e,
        };
        let detail = match error {
            DevError::Remote { message, .. } => message.clone(),
            other => other.to_string(),
        };
        match error.code() {
            "app_not_running" if app == DevApp::Pinohub => "Pinohub が起動していません".to_owned(),
            "app_not_running" => format!("{name} が起動していないか、対応していない版です"),
            "unsupported" => format!("{name} はモバイル表示に対応していません"),
            "internal_error" if detail == "no main window" => {
                "ウィンドウが開いていません".to_owned()
            }
            "invalid_selector" => "CSS セレクターが不正です".to_owned(),
            "no_match" => "一致する要素がありません".to_owned(),
            "wrong_origin" => "アプリの画面が表示されていません".to_owned(),
            "window_hidden" => "ウィンドウが表示されていません".to_owned(),
            "window_minimized" => "ウィンドウが最小化されています".to_owned(),
            "capture_failed" => format!("スクリーンショットを撮れません: {detail}"),
            "eval_error" if detail.is_empty() => "JavaScript のエラー".to_owned(),
            "eval_error" => format!("JavaScript のエラー: {detail}"),
            "timeout" => "応答がありません".to_owned(),
            "busy" => "処理中です".to_owned(),
            "invalid_request" => format!("指定が不正です: {detail}"),
            _ if matches!(error, DevError::Remote { .. }) => {
                format!("{name} でエラーが発生しました")
            }
            _ => format!("失敗しました: {detail}"),
        }
    }
}

/// `json` is `dev <app> eval --json`: its exception is one JSON line, still on stderr.
fn report_error(app: DevApp, error: &Error, json: bool, stderr: &mut impl Write) -> u8 {
    let thrown = match error {
        Error::Dev(DevError::Remote {
            code,
            message,
            stack,
            truncated,
        }) if code == "eval_error" => Some((code, message, stack, *truncated)),
        _ => None,
    };
    if json {
        if let Some((code, message, stack, truncated)) = thrown {
            let value = serde_json::json!({
                "code": code, "message": message, "stack": stack, "truncated": truncated,
            });
            if let Ok(line) = output::json_value(&value) {
                let _ = writeln!(stderr, "{line}");
            }
            return error.exit_code();
        }
    }
    let _ = writeln!(
        stderr,
        "エラー: {}",
        output::escape_human_multiline(&error.message(app))
    );
    if let Some((_, _, stack, truncated)) = thrown {
        if let Some(stack) = stack.as_deref().filter(|stack| !stack.is_empty()) {
            let _ = writeln!(stderr, "{}", output::escape_human_multiline(stack));
        }
        if truncated {
            let _ = writeln!(stderr, "注: 例外を一部省略しました");
        }
    }
    error.exit_code()
}

/// Where the app listens, and where the CLI puts files.
struct Context<'a> {
    app: DevApp,
    endpoint: &'a Endpoint,
    cwd: &'a Path,
    /// What Pinohub Sync writes of its folders; None: no data folder can be told.
    sync_status: Option<PathBuf>,
}

fn eval_code(args: &EvalArgs, stdin: &mut impl Read) -> Result<String, Error> {
    if args.code != "-" {
        return Ok(args.code.clone());
    }
    let mut bytes = Vec::new();
    stdin
        .take(MAX_EVAL_CODE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_EVAL_CODE_BYTES {
        return Err(Error::Usage("コードは 1 MiB までです".to_owned()));
    }
    let code = String::from_utf8(bytes)
        .map_err(|_| Error::Usage("コードが UTF-8 ではありません".to_owned()))?;
    if code.trim().is_empty() {
        return Err(Error::Usage("コードが空です".to_owned()));
    }
    Ok(code)
}

async fn send(
    context: &Context<'_>,
    request: &DevRequest,
    timeout: Duration,
) -> Result<DevPayload, Error> {
    Ok(request_at(context.endpoint, request, timeout + MARGIN).await?)
}

fn unexpected() -> Error {
    Error::Dev(DevError::Protocol("unexpected response".to_owned()))
}

fn write_json(value: &impl Serialize, stdout: &mut impl Write) -> Result<(), Error> {
    let json = output::json_value(value).map_err(io::Error::from)?;
    writeln!(stdout, "{json}")?;
    Ok(())
}

fn write_dom(
    json: bool,
    mode: &DomMode,
    all: bool,
    limit: usize,
    result: &DomResult,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> Result<(), Error> {
    if json {
        return write_json(result, stdout);
    }
    if *mode == DomMode::Count {
        writeln!(stdout, "{}", result.total)?;
        return Ok(());
    }
    let attr = match mode {
        DomMode::Attr { name } => Some(output::escape_human(name)),
        _ => None,
    };
    for (index, found) in result.matches.iter().enumerate() {
        match (&found.value, found.present) {
            (Some(value), true) => {
                writeln!(stdout, "{}", output::escape_human_multiline(value))?;
            }
            _ => {
                let name = attr.as_deref().unwrap_or_default();
                if all {
                    // An empty line keeps one line per match.
                    writeln!(stdout)?;
                    writeln!(stderr, "{} 件目に属性 \"{name}\" がありません", index + 1)?;
                } else {
                    writeln!(stderr, "属性 \"{name}\" がありません")?;
                }
            }
        }
    }
    if result.truncated {
        let mut flags = Vec::new();
        if result.truncated_bytes {
            flags.push("--max-bytes");
        }
        if result.truncated_depth {
            flags.push("--max-depth");
        }
        if all && result.total > limit {
            flags.push("--limit");
        }
        writeln!(
            stderr,
            "注: {} で一部省略しました。{} 件中 {} 件",
            flags.join("、"),
            result.total,
            result.returned
        )?;
    }
    Ok(())
}

/// Creates the file without ever leaving an empty or half-written one.
fn save_png(app: DevApp, path: Option<&Path>, cwd: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let write_new = |path: &Path| -> io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        if let Err(e) = file.write_all(bytes) {
            drop(file);
            let _ = fs::remove_file(path);
            return Err(e);
        }
        Ok(())
    };
    if let Some(path) = path {
        // `join` keeps an absolute path as it is.
        let path = cwd.join(path);
        let mut part = path.clone().into_os_string();
        part.push(format!(".{}.part", std::process::id()));
        let part = PathBuf::from(part);
        write_new(&part)?;
        if let Err(e) = fs::rename(&part, &path) {
            let _ = fs::remove_file(&part);
            return Err(e);
        }
        return Ok(path);
    }
    let stamp = jiff::Zoned::now().strftime("%Y%m%d-%H%M%S").to_string();
    let prefix = app.id();
    for n in 0..1000 {
        let suffix = if n == 0 {
            String::new()
        } else {
            format!("-{n}")
        };
        let path = cwd.join(format!("{prefix}-{stamp}{suffix}.png"));
        match write_new(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

fn write_screenshot(
    app: DevApp,
    args: &ScreenshotArgs,
    result: &ScreenshotResult,
    cwd: &Path,
    stdout: &mut impl Write,
) -> Result<(), Error> {
    let png = base64::engine::general_purpose::STANDARD
        .decode(&result.png_base64)
        .ok()
        .filter(|png| png.len() > PNG_SIGNATURE.len() && png.starts_with(PNG_SIGNATURE))
        .ok_or_else(|| {
            Error::Dev(DevError::Remote {
                code: "capture_failed".to_owned(),
                message: "画像が壊れています".to_owned(),
                stack: None,
                truncated: false,
            })
        })?;
    let path = save_png(app, args.path.as_deref(), cwd, &png)?;
    let path = path.display().to_string();
    if args.json {
        let saved = serde_json::json!({
            "path": path, "width": result.width, "height": result.height, "bytes": png.len(),
        });
        write_json(&saved, stdout)
    } else {
        // Keeps the backslashes of Windows paths.
        writeln!(stdout, "{}", output::escape_human_multiline(&path))?;
        Ok(())
    }
}

fn write_mobile(
    args: &MobileArgs,
    result: &MobileResult,
    stdout: &mut impl Write,
) -> Result<(), Error> {
    if args.json {
        return write_json(result, stdout);
    }
    writeln!(stdout, "{}", if result.forced { "on" } else { "off" })?;
    Ok(())
}

fn write_eval(
    args: &EvalArgs,
    result: &EvalResult,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> Result<(), Error> {
    if args.json {
        return write_json(result, stdout);
    }
    let text = match &result.value {
        serde_json::Value::String(text) if result.json_serializable => text.clone(),
        value if result.json_serializable => {
            serde_json::to_string_pretty(value).map_err(io::Error::from)?
        }
        _ => result.display.clone(),
    };
    writeln!(stdout, "{}", output::escape_human_multiline(&text))?;
    if result.truncated {
        writeln!(stderr, "注: 結果を一部省略しました")?;
    }
    Ok(())
}

/// The status is a file of the app: it is shown only while the app runs. An answer of any kind (also that no window
/// is open) says so.
async fn sync_status(
    args: &SyncArgs,
    context: &Context<'_>,
    stdout: &mut impl Write,
) -> Result<(), Error> {
    if context.app != DevApp::Pinohub {
        return Err(Error::Usage("sync は Pinohub のみです".to_owned()));
    }
    let probe = DevRequest::Mobile {
        action: MobileAction::Status,
    };
    match send(context, &probe, WINDOW_TIMEOUT).await {
        Ok(_) | Err(Error::Dev(DevError::Remote { .. })) => {}
        Err(e) => return Err(e),
    }
    let status = sync::read(context.sync_status.as_deref())?;
    if args.json {
        return write_json(&status, stdout);
    }
    for line in sync::lines(&status) {
        writeln!(stdout, "{}", output::escape_human_multiline(&line))?;
    }
    Ok(())
}

async fn execute(
    action: &DevAction,
    context: &Context<'_>,
    stdin: &mut impl Read,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> Result<(), Error> {
    match action {
        DevAction::Screenshot(args) => {
            match send(context, &DevRequest::Screenshot, WINDOW_TIMEOUT).await? {
                DevPayload::Screenshot(result) => {
                    write_screenshot(context.app, args, &result, context.cwd, stdout)
                }
                _ => Err(unexpected()),
            }
        }
        DevAction::Mobile(args) => {
            let action = match args.action {
                None => MobileAction::Status,
                Some(Switch::On) => MobileAction::On,
                Some(Switch::Off) => MobileAction::Off,
            };
            match send(context, &DevRequest::Mobile { action }, WINDOW_TIMEOUT).await? {
                DevPayload::Mobile(result) => write_mobile(args, &result, stdout),
                _ => Err(unexpected()),
            }
        }
        DevAction::Dom(args) => {
            let request = args.request();
            let DevRequest::Dom {
                mode, all, limit, ..
            } = &request
            else {
                return Err(unexpected());
            };
            match send(context, &request, DOM_TIMEOUT).await? {
                DevPayload::Dom(result) => {
                    write_dom(args.json, mode, *all, *limit, &result, stdout, stderr)
                }
                _ => Err(unexpected()),
            }
        }
        DevAction::Sync(args) => sync_status(args, context, stdout).await,
        DevAction::Eval(args) => {
            let request = DevRequest::Eval {
                code: eval_code(args, stdin)?,
                timeout_ms: args.timeout_ms,
            };
            let timeout = Duration::from_millis(args.timeout_ms);
            match send(context, &request, timeout).await? {
                DevPayload::Eval(result) => write_eval(args, &result, stdout, stderr),
                _ => Err(unexpected()),
            }
        }
    }
}

async fn run_at(
    action: &DevAction,
    context: &Context<'_>,
    stdin: &mut impl Read,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> u8 {
    match execute(action, context, stdin, stdout, stderr).await {
        Ok(()) => 0,
        Err(Error::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe => 0,
        Err(e) => {
            let json = matches!(action, DevAction::Eval(args) if args.json);
            report_error(context.app, &e, json, stderr)
        }
    }
}

pub async fn run(
    args: &DevArgs,
    stdin: &mut impl Read,
    stdout: &mut impl Write,
    stderr: &mut impl Write,
) -> u8 {
    let endpoint = match default_endpoint(args.app.id()) {
        Ok(endpoint) => endpoint,
        Err(e) => return report_error(args.app, &Error::Dev(e), false, stderr),
    };
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(e) => return report_error(args.app, &Error::Io(e), false, stderr),
    };
    let context = Context {
        app: args.app,
        endpoint: &endpoint,
        cwd: &cwd,
        sync_status: sync::status_file(),
    };
    run_at(&args.action, &context, stdin, stdout, stderr).await
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use dev_ipc::{DevResponse, DevServer, DomMatch, HandlerFuture};

    use super::*;
    use crate::args::{Cli, Command};

    struct Test {
        endpoint: Endpoint,
        cwd: tempfile::TempDir,
    }

    fn setup() -> Test {
        let cwd = tempfile::tempdir().unwrap();
        #[cfg(unix)]
        let endpoint = Endpoint::from_path(cwd.path().join("app").join("d.sock"));
        #[cfg(windows)]
        let endpoint = Endpoint::from_pipe_name(format!(
            r"\\.\pipe\3pino-works-pinohub-cli-test-{}",
            dev_ipc::new_secret().unwrap()
        ));
        Test { endpoint, cwd }
    }

    fn png() -> String {
        let mut bytes = PNG_SIGNATURE.to_vec();
        bytes.extend_from_slice(b"data");
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    fn dom(request: &DevRequest) -> DevResponse {
        let DevRequest::Dom {
            selector,
            mode,
            all,
            max_depth,
            max_bytes,
            limit,
        } = request
        else {
            return DevResponse::err("internal_error", "not dom");
        };
        match selector.as_str() {
            selector if selector.starts_with('[') => {
                return DevResponse::err("invalid_selector", selector);
            }
            selector if selector.starts_with(".none") && *mode != DomMode::Count => {
                return DevResponse::err("no_match", selector);
            }
            _ => {}
        }
        let total = if selector == ".none" { 0 } else { 3 };
        let value = format!("{mode:?} {all} {max_depth:?} {max_bytes} {limit}\n\u{1b}");
        let matches = if *mode == DomMode::Count {
            vec![]
        } else {
            vec![DomMatch {
                present: selector != ".bare",
                value: (selector != ".bare").then_some(value),
            }]
        };
        let truncated = selector == ".cut";
        DevResponse::success(DevPayload::Dom(DomResult {
            total,
            returned: matches.len(),
            truncated,
            truncated_bytes: truncated,
            truncated_depth: truncated,
            matches,
        }))
    }

    fn handler(request: DevRequest) -> HandlerFuture {
        Box::pin(async move {
            match &request {
                DevRequest::Dom { .. } => dom(&request),
                DevRequest::Screenshot => {
                    DevResponse::success(DevPayload::Screenshot(ScreenshotResult {
                        png_base64: png(),
                        width: 390,
                        height: 844,
                        bytes: 12,
                    }))
                }
                DevRequest::Mobile { action } => {
                    let forced = *action == MobileAction::On;
                    DevResponse::success(DevPayload::Mobile(MobileResult {
                        forced,
                        is_mobile: forced,
                    }))
                }
                DevRequest::Eval { code, timeout_ms } => match code.as_str() {
                    "boom" => DevResponse::eval_error("Error: boom", Some("at boom:1".into())),
                    "long" => DevResponse {
                        error_truncated: true,
                        ..DevResponse::eval_error("Error: cut", None)
                    },
                    "hidden" => DevResponse::err("window_hidden", "m"),
                    "no-window" => DevResponse::err("internal_error", "no main window"),
                    "unsupported" => {
                        DevResponse::err("unsupported", "mobile layout is not supported")
                    }
                    "undefined" => DevResponse::success(DevPayload::Eval(EvalResult {
                        value_type: "undefined".into(),
                        json_serializable: false,
                        value: serde_json::Value::Null,
                        display: "undefined".into(),
                        truncated: true,
                    })),
                    _ => DevResponse::success(DevPayload::Eval(EvalResult {
                        value_type: "string".into(),
                        json_serializable: true,
                        value: serde_json::json!(format!("{code}|{timeout_ms}")),
                        display: code.clone(),
                        truncated: false,
                    })),
                },
            }
        })
    }

    impl Test {
        async fn run(&self, args: &[&str], input: &str) -> (u8, String, String) {
            let args = ["3pino-works", "dev"].iter().chain(args);
            let Command::Dev(dev) = Cli::try_parse_from(args).unwrap().command;
            let context = Context {
                app: dev.app,
                endpoint: &self.endpoint,
                cwd: self.cwd.path(),
                sync_status: Some(self.cwd.path().join("status.json")),
            };
            let (mut out, mut err) = (Vec::new(), Vec::new());
            let code = run_at(
                &dev.action,
                &context,
                &mut input.as_bytes(),
                &mut out,
                &mut err,
            )
            .await;
            (
                code,
                String::from_utf8(out).unwrap(),
                String::from_utf8(err).unwrap(),
            )
        }

        async fn serve(&self) -> DevServer {
            DevServer::bind_at(self.endpoint.clone(), handler)
                .await
                .unwrap()
        }
    }

    fn json(text: &str) -> serde_json::Value {
        serde_json::from_str(text).unwrap()
    }

    #[tokio::test]
    async fn dom_modes_options_and_notices() {
        let test = setup();
        let _server = test.serve().await;

        let (code, out, err) = test.run(&["pinohub", "dom", "a[href=\"x=y\"] b"], "").await;
        assert_eq!((code, err.as_str()), (0, ""));
        assert_eq!(out, "Outer false None 131072 20\n\\u{1B}\n");

        for (flags, mode) in [
            (&["--inner"][..], "Inner"),
            (&["--text"], "Text"),
            (&["--attr", "-x"], "Attr { name: \"-x\" }"),
            (&["--css", "--accent"], "Css { prop: \"--accent\" }"),
        ] {
            let mut args = vec!["pinohub", "dom", "p"];
            args.extend_from_slice(flags);
            let (code, out, err) = test.run(&args, "").await;
            assert_eq!(code, 0, "{err}");
            assert!(out.starts_with(mode), "{out}");
        }

        let args = [
            "pinohub",
            "dom",
            "p",
            "--all",
            "--max-depth",
            "2",
            "--max-bytes",
            "9",
            "--limit",
            "1",
        ];
        let (_, out, _) = test.run(&args, "").await;
        assert!(out.starts_with("Outer true Some(2) 9 1"), "{out}");

        let (code, out, _) = test.run(&["pinohub", "dom", ".none", "--count"], "").await;
        assert_eq!((code, out.as_str()), (0, "0\n"));
        let (code, out, _) = test
            .run(&["pinohub", "dom", "p", "--count", "--json"], "")
            .await;
        assert_eq!(code, 0);
        assert_eq!(json(&out)["total"], 3);
        assert!(json(&out).get("selector").is_none());

        let (code, out, err) = test
            .run(&["pinohub", "dom", ".bare", "--attr", "title"], "")
            .await;
        assert_eq!((code, out.as_str()), (0, ""));
        assert!(err.contains("属性 \"title\" がありません"), "{err}");

        let (code, out, err) = test
            .run(&["pinohub", "dom", ".bare", "--attr", "a\nb"], "")
            .await;
        assert_eq!((code, out.as_str()), (0, ""));
        assert!(err.contains(r#"属性 "a\nb" がありません"#), "{err}");

        let (code, out, err) = test
            .run(&["pinohub", "dom", ".cut", "--all", "--limit", "1"], "")
            .await;
        assert_eq!(code, 0);
        assert!(!out.is_empty());
        for flag in ["--max-bytes", "--max-depth", "--limit"] {
            assert!(err.contains(flag), "{err}");
        }

        for (selector, exit, text) in [
            (".none[data-secret=dummy-secret]", 1, "一致する要素"),
            ("[dummy-secret", 2, "不正"),
        ] {
            let (code, out, err) = test.run(&["pinohub", "dom", selector], "").await;
            assert_eq!(code, exit, "{err}");
            assert!(out.is_empty());
            assert!(err.contains(text), "{err}");
            assert!(!err.contains("dummy-secret"), "{err}");
        }
    }

    #[tokio::test]
    async fn screenshot_writes_a_png() {
        let test = setup();
        let _server = test.serve().await;

        let (code, out, err) = test.run(&["pinohub", "screenshot", "a = b.png"], "").await;
        assert_eq!(code, 0, "{err}");
        assert!(out.trim_end().ends_with("a = b.png"), "{out}");
        let bytes = fs::read(test.cwd.path().join("a = b.png")).unwrap();
        assert!(bytes.starts_with(PNG_SIGNATURE));

        // Without a path: two new files named after the target app with a timestamp.
        let mut paths = Vec::new();
        for _ in 0..2 {
            let (code, out, err) = test.run(&["disnans", "screenshot", "--json"], "").await;
            assert_eq!(code, 0, "{err}");
            let value = json(&out);
            assert_eq!(value["width"], 390);
            assert_eq!(value["bytes"], 12);
            paths.push(PathBuf::from(value["path"].as_str().unwrap()));
        }
        assert_ne!(paths[0], paths[1]);
        for path in paths {
            assert_eq!(path.parent(), Some(test.cwd.path()));
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            assert!(name.starts_with("disnans-") && name.ends_with(".png"));
            assert!(path.exists());
        }
    }

    #[test]
    fn an_empty_or_corrupt_image_is_never_written() {
        let dir = tempfile::tempdir().unwrap();
        let args = ScreenshotArgs {
            path: Some("x.png".into()),
            json: false,
        };
        for png_base64 in ["", "bm90IGEgcG5n", "!!"] {
            let result = ScreenshotResult {
                png_base64: png_base64.into(),
                width: 1,
                height: 1,
                bytes: 0,
            };
            let error =
                write_screenshot(DevApp::Pinohub, &args, &result, dir.path(), &mut Vec::new())
                    .unwrap_err();
            assert_eq!(error.exit_code(), 1);
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn mobile_eval_and_app_specific_errors() {
        let test = setup();
        let _server = test.serve().await;

        for (args, expected) in [
            (&["pinohub", "mobile"][..], "off\n"),
            (&["pinohub", "mobile", "on"], "on\n"),
            (&["pinohub", "mobile", "off"], "off\n"),
        ] {
            let (code, out, _) = test.run(args, "").await;
            assert_eq!((code, out.as_str()), (0, expected));
        }
        let (_, out, _) = test.run(&["pinohub", "mobile", "on", "--json"], "").await;
        assert_eq!(
            json(&out),
            serde_json::json!({"forced": true, "is_mobile": true})
        );

        for args in [
            ["pinohub", "eval", "--json", "1+1"],
            ["pinohub", "eval", "1+1", "--json"],
        ] {
            let (code, out, err) = test.run(&args, "").await;
            assert_eq!(code, 0, "{err}");
            assert_eq!(json(&out)["value"], "1+1|5000");
            assert_eq!(json(&out)["type"], "string");
        }
        let (_, out, _) = test
            .run(&["pinohub", "eval", "-1", "--timeout-ms", "100"], "")
            .await;
        assert_eq!(out, "-1|100\n");
        let (_, out, _) = test.run(&["pinohub", "eval", "-"], "const a = 1;").await;
        assert_eq!(out, "const a = 1;|5000\n");
        let (code, _, _) = test.run(&["pinohub", "eval", "-"], "  ").await;
        assert_eq!(code, 2);

        let (code, out, err) = test.run(&["pinohub", "eval", "undefined"], "").await;
        assert_eq!((code, out.as_str()), (0, "undefined\n"));
        assert!(err.contains("省略"), "{err}");

        let (code, out, err) = test.run(&["pinohub", "eval", "boom"], "").await;
        assert_eq!((code, out.as_str()), (1, ""));
        assert!(
            err.contains("Error: boom") && err.contains("at boom:1"),
            "{err}"
        );
        assert!(!err.contains("省略"), "{err}");
        let (code, out, err) = test.run(&["pinohub", "eval", "boom", "--json"], "").await;
        assert_eq!((code, out.as_str()), (1, ""));
        assert_eq!(
            json(&err),
            serde_json::json!({
                "code": "eval_error", "message": "Error: boom", "stack": "at boom:1",
                "truncated": false,
            })
        );
        let (_, _, err) = test.run(&["pinohub", "eval", "long"], "").await;
        assert!(err.contains("Error: cut") && err.contains("省略"), "{err}");
        let (_, _, err) = test.run(&["pinohub", "eval", "long", "--json"], "").await;
        assert_eq!(json(&err)["truncated"], true);

        let (code, _, err) = test.run(&["pinohub", "eval", "hidden"], "").await;
        assert_eq!(code, 1);
        assert!(err.contains("表示されていません"), "{err}");

        let (code, _, err) = test.run(&["pinohub", "eval", "no-window"], "").await;
        assert_eq!(code, 1);
        assert!(err.contains("ウィンドウが開いていません"), "{err}");

        let (code, _, err) = test.run(&["fixplor", "eval", "unsupported"], "").await;
        assert_eq!(code, 1);
        assert!(
            err.contains("Fixplor はモバイル表示に対応していません"),
            "{err}"
        );
    }

    #[tokio::test]
    async fn sync_shows_what_the_running_app_wrote() {
        let test = setup();
        let (code, _, err) = test.run(&["pinohub", "sync"], "").await;
        assert_eq!(code, 3, "{err}");

        let _server = test.serve().await;
        let (code, out, _) = test.run(&["pinohub", "sync"], "").await;
        assert_eq!((code, out.as_str()), (0, "同期フォルダはありません\n"));
        fs::write(
            test.cwd.path().join("status.json"),
            r#"{"version":"0.4.0","updatedMs":1,"attention":2,"folders":[{"name":"notes","path":"notes",
                "root":"~/notes\u001b","state":"confirm","conflicts":1,"problems":2,
                "confirm":{"deleted":240,"changed":0},"lastSyncedMs":null}]}"#,
        )
        .unwrap();
        let (code, out, err) = test.run(&["pinohub", "sync"], "").await;
        assert_eq!(code, 0, "{err}");
        assert!(
            out.contains("notes: 確認が必要") && out.contains("競合 1 件"),
            "{out}"
        );
        assert!(
            out.contains("削除 240 件") && !out.contains('\u{1b}'),
            "{out}"
        );
        let (_, out, _) = test.run(&["pinohub", "sync", "--json"], "").await;
        assert_eq!(json(&out)["folders"][0]["state"], "confirm");

        for (status, text) in [
            (
                r#"{"folders":[{"name":"a","state":"pausing"}]}"#,
                "a: 停止処理中",
            ),
            (
                r#"{"folders":[{"name":"a","state":"reverting"}]}"#,
                "a: 元に戻す処理中",
            ),
            (
                r#"{"folders":[],"unreadable":true}"#,
                "同期の設定を読み込めません",
            ),
        ] {
            fs::write(test.cwd.path().join("status.json"), status).unwrap();
            let (_, out, _) = test.run(&["pinohub", "sync"], "").await;
            assert!(out.contains(text), "{out}");
        }

        let (code, _, err) = test.run(&["disnans", "sync"], "").await;
        assert_eq!(code, 2, "{err}");
    }

    #[tokio::test]
    async fn says_when_the_app_is_not_running_or_unsupported() {
        let test = setup();
        let (code, out, err) = test.run(&["pinohub", "mobile"], "").await;
        assert_eq!((code, out.as_str()), (3, ""));
        assert!(err.contains("Pinohub が起動していません"), "{err}");

        let (code, out, err) = test.run(&["fixplor", "mobile"], "").await;
        assert_eq!((code, out.as_str()), (3, ""));
        assert!(
            err.contains("Fixplor が起動していないか、対応していない版です"),
            "{err}"
        );
    }
}
