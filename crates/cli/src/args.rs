use clap::{Args, Parser, Subcommand, ValueEnum};
use dev_ipc::{
    DevRequest, DomMode, DEFAULT_EVAL_TIMEOUT_MS, DEFAULT_LIMIT, DEFAULT_MAX_BYTES,
    MAX_ALLOWED_BYTES, MAX_ALLOWED_DEPTH, MAX_ALLOWED_LIMIT, MAX_EVAL_TIMEOUT_MS,
    MIN_EVAL_TIMEOUT_MS,
};

/// Pinohub のコマンドラインクライアント。
#[derive(Debug, Parser)]
#[command(name = "3pino-works", version, about, arg_required_else_help = true)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// 起動中のデスクトップ版アプリを操作する（開発者向け）。
    Dev(DevArgs),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum DevApp {
    Disnans,
    Pinohub,
    Fixplor,
    Offsave,
    Kakiume,
}

impl DevApp {
    pub fn id(self) -> &'static str {
        match self {
            Self::Disnans => "disnans",
            Self::Pinohub => "pinohub",
            Self::Fixplor => "fixplor",
            Self::Offsave => "offsave",
            Self::Kakiume => "kakiume",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Disnans => "Disnans",
            Self::Pinohub => "Pinohub",
            Self::Fixplor => "Fixplor",
            Self::Offsave => "Offsave",
            Self::Kakiume => "Kakiume",
        }
    }
}

#[derive(Debug, Args)]
pub struct DevArgs {
    /// 対象のアプリ。
    #[arg(value_enum)]
    pub app: DevApp,

    #[command(subcommand)]
    pub action: DevAction,
}

#[derive(Debug, Subcommand)]
pub enum DevAction {
    /// アプリの画面を PNG で保存する。
    Screenshot(ScreenshotArgs),
    /// モバイルの表示を切り替える。
    Mobile(MobileArgs),
    /// CSS セレクターに一致する要素を取得する。
    Dom(DomArgs),
    /// JavaScript を実行する。
    Eval(EvalArgs),
    /// Pinohub Sync の同期の状態を表示する（Pinohub のみ）。
    Sync(SyncArgs),
}

#[derive(Debug, Args)]
pub struct SyncArgs {
    /// JSON で出力する。
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ScreenshotArgs {
    /// 保存先。省略時は <アプリ>-日時.png。
    #[arg(value_name = "PATH", value_parser = non_empty_path)]
    pub path: Option<std::path::PathBuf>,

    /// JSON で出力する。
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Switch {
    On,
    Off,
}

#[derive(Debug, Args)]
pub struct MobileArgs {
    /// 省略時は今の状態を表示。
    pub action: Option<Switch>,

    /// JSON で出力する。
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
#[command(group = clap::ArgGroup::new("mode"))]
pub struct DomArgs {
    /// CSS セレクター。
    #[arg(value_name = "SELECTOR", value_parser = non_empty)]
    pub selector: String,

    /// 一致するすべての要素を取得する。
    #[arg(long)]
    pub all: bool,

    /// テキスト。
    #[arg(long, group = "mode")]
    pub text: bool,

    /// innerHTML。
    #[arg(long, group = "mode")]
    pub inner: bool,

    /// 属性の値。
    #[arg(long, group = "mode", value_name = "NAME", value_parser = non_empty, allow_hyphen_values = true)]
    pub attr: Option<String>,

    /// 計算後の CSS の値。
    #[arg(long, group = "mode", value_name = "PROP", value_parser = non_empty, allow_hyphen_values = true)]
    pub css: Option<String>,

    /// 一致する数。
    #[arg(long, group = "mode", conflicts_with_all = ["all", "max_depth", "max_bytes", "limit"])]
    pub count: bool,

    /// 子孫をたどる深さの上限（0〜128）。
    #[arg(long, value_name = "N", value_parser = depth_arg, conflicts_with_all = ["text", "attr", "css"])]
    pub max_depth: Option<usize>,

    /// 出力の上限バイト（1〜2097152、既定 131072）。
    #[arg(long, value_name = "N", value_parser = max_bytes_arg)]
    pub max_bytes: Option<usize>,

    /// 要素数の上限（1〜200、既定 20）。
    #[arg(long, value_name = "N", value_parser = limit_arg)]
    pub limit: Option<usize>,

    /// JSON で出力する。
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct EvalArgs {
    /// JavaScript。- は標準入力。
    #[arg(value_name = "CODE", value_parser = non_empty, allow_hyphen_values = true)]
    pub code: String,

    /// 待つ時間ミリ秒（100〜30000）。
    #[arg(long, value_name = "N", default_value_t = DEFAULT_EVAL_TIMEOUT_MS,
          value_parser = clap::value_parser!(u64).range(MIN_EVAL_TIMEOUT_MS..=MAX_EVAL_TIMEOUT_MS))]
    pub timeout_ms: u64,

    /// JSON で出力する。
    #[arg(long)]
    pub json: bool,
}

fn non_empty(value: &str) -> Result<String, String> {
    if value.trim().is_empty() {
        Err("空です".to_owned())
    } else {
        Ok(value.to_owned())
    }
}

fn non_empty_path(value: &str) -> Result<std::path::PathBuf, String> {
    non_empty(value).map(std::path::PathBuf::from)
}

impl DomArgs {
    pub fn request(&self) -> DevRequest {
        let mode = if self.text {
            DomMode::Text
        } else if self.inner {
            DomMode::Inner
        } else if let Some(name) = &self.attr {
            DomMode::Attr { name: name.clone() }
        } else if let Some(prop) = &self.css {
            DomMode::Css { prop: prop.clone() }
        } else if self.count {
            DomMode::Count
        } else {
            DomMode::Outer
        };
        DevRequest::Dom {
            selector: self.selector.clone(),
            mode,
            all: self.all,
            max_depth: self.max_depth,
            max_bytes: self.max_bytes.unwrap_or(DEFAULT_MAX_BYTES),
            limit: self.limit.unwrap_or(DEFAULT_LIMIT),
        }
    }
}

fn bounded(value: &str, min: usize, max: usize) -> Result<usize, String> {
    value
        .parse()
        .ok()
        .filter(|n| (min..=max).contains(n))
        .ok_or_else(|| format!("{min}〜{max} の整数ではありません"))
}

fn depth_arg(value: &str) -> Result<usize, String> {
    bounded(value, 0, MAX_ALLOWED_DEPTH)
}

fn max_bytes_arg(value: &str) -> Result<usize, String> {
    bounded(value, 1, MAX_ALLOWED_BYTES)
}

fn limit_arg(value: &str) -> Result<usize, String> {
    bounded(value, 1, MAX_ALLOWED_LIMIT)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::error::ErrorKind;

    fn dev(args: &[&str]) -> Result<DevArgs, clap::Error> {
        let args = ["3pino-works", "dev"].iter().chain(args);
        Cli::try_parse_from(args).map(|cli| match cli.command {
            Command::Dev(dev) => dev,
        })
    }

    #[test]
    fn parses_every_supported_app_and_rejects_unknown_apps() {
        for (name, expected) in [
            ("disnans", DevApp::Disnans),
            ("pinohub", DevApp::Pinohub),
            ("fixplor", DevApp::Fixplor),
            ("offsave", DevApp::Offsave),
            ("kakiume", DevApp::Kakiume),
        ] {
            let parsed = dev(&[name, "mobile"]).unwrap();
            assert_eq!(parsed.app, expected);
            assert_eq!(parsed.app.id(), name);
        }
        assert!(dev(&["widfull", "mobile"]).is_err());
        assert!(dev(&["unknown", "mobile"]).is_err());
    }

    #[test]
    fn dev_parses_every_subcommand() {
        assert!(matches!(
            dev(&["pinohub", "screenshot"]),
            Ok(DevArgs {
                action: DevAction::Screenshot(ScreenshotArgs {
                    path: None,
                    json: false
                }),
                ..
            })
        ));
        assert!(matches!(
            dev(&["disnans", "screenshot", "a = b.png", "--json"]),
            Ok(DevArgs {
                action: DevAction::Screenshot(ScreenshotArgs { path: Some(path), json: true }),
                ..
            }) if path == std::path::Path::new("a = b.png")
        ));
        for (args, expected) in [
            (&["pinohub", "mobile"][..], None),
            (&["pinohub", "mobile", "on"], Some(Switch::On)),
            (&["pinohub", "mobile", "off", "--json"], Some(Switch::Off)),
        ] {
            assert!(matches!(
                dev(args),
                Ok(DevArgs {
                    action: DevAction::Mobile(m),
                    ..
                }) if m.action == expected
            ));
        }
        let request = |args: &[&str]| match dev(args) {
            Ok(DevArgs {
                action: DevAction::Dom(dom),
                ..
            }) => dom.request(),
            other => panic!("not dom: {other:?}"),
        };
        for (flags, expected) in [
            (&[][..], DomMode::Outer),
            (&["--text"], DomMode::Text),
            (&["--inner"], DomMode::Inner),
            (&["--attr", "-x"], DomMode::Attr { name: "-x".into() }),
            (
                &["--css", "--accent"],
                DomMode::Css {
                    prop: "--accent".into(),
                },
            ),
            (
                &["--css=--accent"],
                DomMode::Css {
                    prop: "--accent".into(),
                },
            ),
            (&["--count"], DomMode::Count),
        ] {
            let mut args = vec!["pinohub", "dom", "a[href=\"x=y z\"]", "--json"];
            args.extend_from_slice(flags);
            assert!(matches!(
                request(&args),
                DevRequest::Dom { selector, mode, all: false, .. }
                    if selector == "a[href=\"x=y z\"]" && mode == expected
            ));
        }
        assert!(matches!(
            request(&[
                "pinohub",
                "dom",
                "p",
                "--all",
                "--limit",
                "2",
                "--max-depth",
                "1"
            ]),
            DevRequest::Dom {
                all: true,
                limit: 2,
                max_depth: Some(1),
                ..
            }
        ));
        for args in [
            &["pinohub", "eval", "--json", "1 === 1"][..],
            &["pinohub", "eval", "1 === 1", "--json"],
        ] {
            assert!(matches!(
                dev(args),
                Ok(DevArgs {
                    action: DevAction::Eval(e),
                    ..
                }) if e.code == "1 === 1" && e.json && e.timeout_ms == 5000
            ));
        }
        assert!(matches!(
            dev(&["pinohub", "sync", "--json"]),
            Ok(DevArgs {
                action: DevAction::Sync(SyncArgs { json: true }),
                ..
            })
        ));
        for code in ["-1", "-", "code=1"] {
            assert!(matches!(
                dev(&["pinohub", "eval", code]),
                Ok(DevArgs {
                    action: DevAction::Eval(e),
                    ..
                }) if e.code == code
            ));
        }
    }

    #[test]
    fn dev_rejects_bad_values_and_exclusive_flags() {
        for bad in [
            &["pinohub", "dom"][..],
            &["pinohub", "dom", " "],
            &["pinohub", "dom", "p", "a"],
            &["pinohub", "dom", "p", "--all", "--all"],
            &["pinohub", "dom", "p", "--attr", ""],
            &["pinohub", "dom", "p", "--attr", "a", "--inner"],
            &["pinohub", "dom", "p", "--attr", "a", "--css", "b"],
            &["pinohub", "dom", "p", "--count", "--text"],
            &["pinohub", "dom", "p", "--count", "--all"],
            &["pinohub", "dom", "p", "--count", "--max-depth", "1"],
            &["pinohub", "dom", "p", "--count", "--max-bytes", "1"],
            &["pinohub", "dom", "p", "--count", "--limit", "1"],
            &["pinohub", "dom", "p", "--text", "--max-depth", "1"],
            &["pinohub", "dom", "p", "--attr", "a", "--max-depth", "1"],
            &["pinohub", "dom", "p", "--css", "a", "--max-depth", "1"],
            &["pinohub", "dom", "p", "--max-depth", "129"],
            &["pinohub", "dom", "p", "--max-bytes", "0"],
            &["pinohub", "dom", "p", "--max-bytes", "2097153"],
            &["pinohub", "dom", "p", "--limit", "201"],
            &["pinohub", "mobile", "toggle"],
            &["pinohub", "screenshot", ""],
            &["pinohub", "eval"],
            &["pinohub", "eval", " "],
            &["pinohub", "eval", "1", "--timeout-ms", "99"],
            &["pinohub", "eval", "1", "--timeout-ms", "30001"],
        ] {
            assert!(dev(bad).is_err(), "{bad:?}");
        }
        let missing_app = Cli::try_parse_from(["3pino-works", "dev", "dom", "p"]).unwrap_err();
        assert_eq!(missing_app.kind(), ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn help_and_version_are_successful() {
        for flag in ["--help", "--version"] {
            let error = Cli::try_parse_from(["3pino-works", flag]).unwrap_err();
            assert_eq!(
                error.kind(),
                if flag == "--help" {
                    ErrorKind::DisplayHelp
                } else {
                    ErrorKind::DisplayVersion
                }
            );
        }
    }
}
