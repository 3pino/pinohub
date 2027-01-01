use std::path::PathBuf;

use clap::Parser;
use dev_ipc::{DevResponse, DevServer, EvalResult, HandlerFuture};

use super::*;
use crate::args::{Cli, Command};

struct Test {
    endpoint: Endpoint,
    dir: tempfile::TempDir,
}

fn setup() -> Test {
    let dir = tempfile::tempdir().unwrap();
    #[cfg(unix)]
    let endpoint = Endpoint::from_path(dir.path().join("app").join("d.sock"));
    #[cfg(windows)]
    let endpoint = Endpoint::from_pipe_name(format!(
        r"\\.\pipe\3pino-works-theme-cli-test-{}",
        dev_ipc::new_secret().unwrap()
    ));
    Test { endpoint, dir }
}

/// An app whose answer depends on the theme it is given.
fn handler(request: DevRequest) -> HandlerFuture {
    Box::pin(async move {
        let DevRequest::Eval { code, .. } = request else {
            return DevResponse::err("internal_error", "not eval");
        };
        assert!(code.starts_with("const css = \""), "{code}");
        assert!(code.contains("replaceSync"), "{code}");
        let report = if code.contains("--accnt") {
            serde_json::json!({
                "variables": 2,
                "unread": ["--text", "--hue"],
                "unknown": ["--accnt"],
                "invalid": [{"name": "--bg", "value": "lihgt-dark(#fff, #000)", "kind": "color"}],
            })
        } else {
            serde_json::json!({"variables": 0, "unread": [], "unknown": [], "invalid": []})
        };
        DevResponse::success(DevPayload::Eval(EvalResult {
            value_type: "object".into(),
            json_serializable: true,
            value: report,
            display: String::new(),
            truncated: false,
        }))
    })
}

impl Test {
    fn shared(&self) -> PathBuf {
        self.dir.path().join("shared")
    }

    fn theme(&self, name: &str, css: &str) {
        let themes = self.shared().join("themes");
        std::fs::create_dir_all(&themes).unwrap();
        std::fs::write(themes.join(format!("{name}.css")), css).unwrap();
    }

    async fn run(&self, args: &[&str]) -> (u8, String, String) {
        let args = ["3pino-works", "theme"].iter().chain(args);
        let Command::Theme(theme) = Cli::try_parse_from(args).unwrap().command else {
            panic!("not theme");
        };
        let find = |_: DevApp| Ok(self.endpoint.clone());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = run_at(&theme.action, &self.shared(), &find, &mut out, &mut err).await;
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }
}

#[tokio::test]
async fn themes_are_listed_and_turned_on_and_off() {
    let test = setup();
    let (code, out, err) = test.run(&["list"]).await;
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(out.starts_with("all apps: none\nnot on: none\n"), "{out}");

    let (code, _, err) = test.run(&["on", "a"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("there is no theme \"a\""), "{err}");
    assert!(!test.shared().join("settings.jsonc").exists());

    test.theme("a", "x{}");
    test.theme("b", "x{}");
    let (code, out, err) = test.run(&["on", "b.css"]).await;
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(out, "b is on for all apps\nall apps: b\n");
    let (_, out, _) = test.run(&["on", "b"]).await;
    assert!(out.starts_with("b is already on for all apps\n"), "{out}");

    // An app which follows all apps has it already, and stays following them
    let (_, out, _) = test.run(&["on", "b", "--app", "kakiume"]).await;
    assert_eq!(out, "b is already on for kakiume\nkakiume: b\n");

    let (code, out, _) = test.run(&["on", "a", "--app", "kakiume"]).await;
    assert_eq!(code, 0);
    assert!(out.contains("kakiume: a, b\n"), "{out}");
    assert!(out.contains("note: kakiume has themes of its own now"), "{out}");
    assert!(out.contains("note: after a come b,"), "{out}");

    let (_, out, _) = test.run(&["list"]).await;
    assert!(
        out.starts_with("all apps: b\nkakiume (its own): a, b\nnot on: none\n"),
        "{out}"
    );

    let (_, out, _) = test.run(&["off", "b"]).await;
    assert!(out.starts_with("b is off for all apps\nall apps: none\n"), "{out}");
    assert!(out.contains("kakiume has themes of its own and still uses b (--app kakiume)"), "{out}");

    let (_, out, _) = test.run(&["on", "a"]).await;
    assert!(!out.contains("note:"), "{out}");
    let (_, out, _) = test.run(&["off", "a", "--app", "kakiume"]).await;
    assert!(out.starts_with("a is off for kakiume\nkakiume: b\n"), "{out}");

    let (code, _, err) = test.run(&["off", "nothing"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("there is no theme"), "{err}");

    let (code, out, _) = test.run(&["follow", "kakiume"]).await;
    assert_eq!((code, out.as_str()), (0, "kakiume follows all apps\nkakiume: a\n"));
    let (_, out, _) = test.run(&["follow", "kakiume"]).await;
    assert!(out.starts_with("kakiume already follows all apps\n"), "{out}");
    let (_, out, _) = test.run(&["list"]).await;
    assert!(out.starts_with("all apps: a\nnot on: b\n"), "{out}");
}

#[tokio::test]
async fn a_file_which_is_gone_can_be_turned_off_and_broken_settings_are_kept() {
    let test = setup();
    test.theme("a", "x{}");
    test.run(&["on", "a"]).await;
    std::fs::remove_file(test.shared().join("themes").join("a.css")).unwrap();
    let (_, out, _) = test.run(&["list"]).await;
    assert!(out.starts_with("all apps: a (no file)\n"), "{out}");
    let (code, out, err) = test.run(&["off", "a"]).await;
    assert_eq!((code, err.as_str()), (0, ""), "{out}");

    let settings = test.shared().join("settings.jsonc");
    std::fs::write(&settings, "{ broken").unwrap();
    test.theme("a", "x{}");
    for args in [&["list"][..], &["on", "a"]] {
        let (code, out, err) = test.run(args).await;
        assert_eq!((code, out.as_str()), (1, ""));
        assert!(err.contains("cannot read the themes"), "{err}");
    }
    assert_eq!(std::fs::read_to_string(settings).unwrap(), "{ broken");
}

#[tokio::test]
async fn check_tells_what_the_running_app_finds() {
    let test = setup();
    test.theme("bad", ":root { --accnt: red; --bg: lihgt-dark(#fff, #000); }");
    test.theme("empty", "/* nothing */");

    let (code, out, err) = test.run(&["check", "bad", "disnans"]).await;
    assert_eq!((code, out.as_str()), (3, ""));
    assert!(err.contains("Disnans is not running"), "{err}");

    let _server = DevServer::bind_at(test.endpoint.clone(), handler)
        .await
        .unwrap();
    let (code, out, err) = test.run(&["check", "bad", "disnans"]).await;
    assert_eq!((code, err.as_str()), (1, ""));
    assert_eq!(
        out,
        "error: not read: --text, --hue (a bracket or a semicolon may be missing where the first of these is)\n\
         error: --bg: lihgt-dark(#fff, #000) is not a color\n\
         warning: --accnt: Disnans does not use this variable\n\
         bad in Disnans: variables set 2, errors 2, warnings 1\n\
         note: bad is not on for disnans (`3pino-works theme on`)\n"
    );

    test.run(&["on", "empty"]).await;
    let (code, out, _) = test.run(&["check", "empty", "pinohub"]).await;
    assert_eq!(code, 0);
    assert!(out.starts_with("warning: no variable is set"), "{out}");
    assert!(!out.contains("note:"), "{out}");

    let (code, _, err) = test.run(&["check", "nothing", "pinohub"]).await;
    assert_eq!(code, 1);
    assert!(err.contains("there is no theme"), "{err}");
}

#[tokio::test]
async fn the_guide_has_the_steps_before_the_variables() {
    let test = setup();
    let (code, out, _) = test.run(&["guide"]).await;
    assert_eq!(code, 0);
    assert!(out.starts_with("3pino Works themes"), "{out}");
    assert!(out.ends_with(TOKENS));
}
