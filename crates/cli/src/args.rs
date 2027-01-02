use clap::{Args, Parser, Subcommand, ValueEnum};
use dev_ipc::{
    DevRequest, DomMode, DEFAULT_EVAL_TIMEOUT_MS, DEFAULT_LIMIT, DEFAULT_MAX_BYTES,
    MAX_ALLOWED_BYTES, MAX_ALLOWED_DEPTH, MAX_ALLOWED_LIMIT, MAX_EVAL_TIMEOUT_MS,
    MIN_EVAL_TIMEOUT_MS,
};

use std::ffi::OsString;
use std::path::PathBuf;

use crate::sync::args::SyncArgs;
use crate::theme::args::ThemeArgs;

/// Command line client of Pinohub.
#[derive(Debug, Parser)]
#[command(name = "3pino-works", version, about, arg_required_else_help = true)]
#[command(after_help = "For AI agents: `3pino-works guide` lists the guides.")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Control a running desktop app (for developers).
    Dev(DevArgs),
    /// Work with the folders of Pinohub Sync.
    Sync(SyncArgs),
    /// Choose and check the themes of the apps.
    Theme(ThemeArgs),
    /// List the guides for AI agents.
    Guide,
    /// Run Kakiume's commands: `guide`, `check`, `preview` for the picture of the candidate window, and others.
    #[command(disable_help_flag = true)]
    Kakiume(AppArgs),
    /// Run the commands of Disnans's command line client.
    #[command(disable_help_flag = true)]
    Disnans(AppArgs),
}

#[derive(Debug, Args)]
pub struct AppArgs {
    /// Passed on to the app's command.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub args: Vec<OsString>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum DevApp {
    Disnans,
    Pinohub,
    Fixplor,
    Offsave,
    Kakiume,
    Hastrok,
}

impl DevApp {
    pub fn id(self) -> &'static str {
        match self {
            Self::Disnans => "disnans",
            Self::Pinohub => "pinohub",
            Self::Fixplor => "fixplor",
            Self::Offsave => "offsave",
            Self::Kakiume => "kakiume",
            Self::Hastrok => "hastrok",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Disnans => "Disnans",
            Self::Pinohub => "Pinohub",
            Self::Fixplor => "Fixplor",
            Self::Offsave => "Offsave",
            Self::Kakiume => "Kakiume",
            Self::Hastrok => "Hastrok",
        }
    }
}

#[derive(Debug, Args)]
pub struct DevArgs {
    /// The app.
    #[arg(value_enum)]
    pub app: DevApp,

    #[command(subcommand)]
    pub action: DevAction,
}

#[derive(Debug, Subcommand)]
pub enum DevAction {
    /// Save the app's screen as a PNG.
    Screenshot(ScreenshotArgs),
    /// Switch the mobile layout.
    Mobile(MobileArgs),
    /// Get the elements which match a CSS selector.
    Dom(DomArgs),
    /// Run JavaScript.
    Eval(EvalArgs),
    /// Show the app's recent warnings and errors.
    Logs(LogsArgs),
}

#[derive(Debug, Args)]
pub struct LogsArgs {
    /// Print JSON.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct ScreenshotArgs {
    /// Where to save. <app>-<date and time>.png when omitted.
    #[arg(value_name = "PATH", value_parser = non_empty_path)]
    pub path: Option<PathBuf>,

    /// Print JSON.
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
    /// Shown when omitted.
    pub action: Option<Switch>,

    /// Print JSON.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
#[command(group = clap::ArgGroup::new("mode"))]
pub struct DomArgs {
    /// CSS selector.
    #[arg(value_name = "SELECTOR", value_parser = non_empty)]
    pub selector: String,

    /// Get every element which matches.
    #[arg(long)]
    pub all: bool,

    /// The text.
    #[arg(long, group = "mode")]
    pub text: bool,

    /// The innerHTML.
    #[arg(long, group = "mode")]
    pub inner: bool,

    /// The value of an attribute.
    #[arg(long, group = "mode", value_name = "NAME", value_parser = non_empty, allow_hyphen_values = true)]
    pub attr: Option<String>,

    /// The computed value of a CSS property.
    #[arg(long, group = "mode", value_name = "PROP", value_parser = non_empty, allow_hyphen_values = true)]
    pub css: Option<String>,

    /// How many elements match.
    #[arg(long, group = "mode", conflicts_with_all = ["all", "max_depth", "max_bytes", "limit"])]
    pub count: bool,

    /// How deep to go into descendants (0 to 128).
    #[arg(long, value_name = "N", value_parser = depth_arg, conflicts_with_all = ["text", "attr", "css"])]
    pub max_depth: Option<usize>,

    /// The most bytes to print (1 to 2097152, default 131072).
    #[arg(long, value_name = "N", value_parser = max_bytes_arg)]
    pub max_bytes: Option<usize>,

    /// The most elements to get (1 to 200, default 20).
    #[arg(long, value_name = "N", value_parser = limit_arg)]
    pub limit: Option<usize>,

    /// Print JSON.
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct EvalArgs {
    /// JavaScript. - reads the input.
    #[arg(value_name = "CODE", value_parser = non_empty, allow_hyphen_values = true)]
    pub code: String,

    /// How long to wait in milliseconds (100 to 30000).
    #[arg(long, value_name = "N", default_value_t = DEFAULT_EVAL_TIMEOUT_MS,
          value_parser = clap::value_parser!(u64).range(MIN_EVAL_TIMEOUT_MS..=MAX_EVAL_TIMEOUT_MS))]
    pub timeout_ms: u64,

    /// Print JSON.
    #[arg(long)]
    pub json: bool,
}

pub(crate) fn non_empty(value: &str) -> Result<String, String> {
    if value.trim().is_empty() {
        Err("empty".to_owned())
    } else {
        Ok(value.to_owned())
    }
}

pub(crate) fn non_empty_path(value: &str) -> Result<PathBuf, String> {
    non_empty(value).map(PathBuf::from)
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
        .ok_or_else(|| format!("not an integer from {min} to {max}"))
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
            other => panic!("not dev: {other:?}"),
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
            ("hastrok", DevApp::Hastrok),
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

    fn helps(command: &mut clap::Command, into: &mut Vec<String>) {
        into.push(command.render_long_help().to_string());
        for sub in command.get_subcommands_mut() {
            helps(sub, into);
        }
    }

    #[test]
    fn every_help_is_english_and_sync_names_list_first() {
        let mut command = <Cli as clap::CommandFactory>::command();
        command.build();
        let mut all = Vec::new();
        helps(&mut command, &mut all);
        for help in all {
            assert!(help.is_ascii(), "{help}");
        }
        let sync = command.find_subcommand("sync").unwrap();
        assert_eq!(sync.get_subcommands().next().unwrap().get_name(), "list");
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
