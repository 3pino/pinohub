mod apps;
mod args;
mod dev;
mod output;
mod sync;
mod theme;
#[cfg(any(windows, test))]
mod user_path;

use std::ffi::OsString;
use std::io::{self, IsTerminal};
use std::process::ExitCode;

use args::{Cli, Command};
use clap::Parser;

fn is_dev_dom(args: &[OsString]) -> bool {
    use clap::ValueEnum as _;

    let mut words = args.iter().skip(1);
    matches!(words.next().and_then(|w| w.to_str()), Some("dev"))
        && words
            .next()
            .and_then(|w| w.to_str())
            .is_some_and(|w| args::DevApp::from_str(w, false).is_ok())
        && matches!(words.next().and_then(|w| w.to_str()), Some("dom"))
}

#[tokio::main]
async fn main() -> ExitCode {
    let argv: Vec<_> = std::env::args_os().collect();
    // For the installer hooks only; kept out of clap so that it is not documented.
    #[cfg(windows)]
    if argv.get(1).is_some_and(|a| a == "__path") {
        return user_path::run(argv.get(2));
    }
    let cli = match Cli::try_parse_from(&argv) {
        Ok(cli) => cli,
        Err(error) if error.use_stderr() && is_dev_dom(&argv) => {
            // Clap normally prints the argument that failed to parse; it may contain a secret.
            eprintln!("error: invalid dom arguments");
            return ExitCode::from(2);
        }
        Err(error) => error.exit(),
    };
    match &cli.command {
        Command::Dev(args) => ExitCode::from(
            dev::run(
                args,
                &mut io::stdin().lock(),
                &mut io::stdout().lock(),
                &mut io::stderr().lock(),
            )
            .await,
        ),
        Command::Theme(args) => ExitCode::from(
            theme::run(args, &mut io::stdout().lock(), &mut io::stderr().lock()).await,
        ),
        Command::Kakiume(app) => {
            apps::run(apps::App::Kakiume, &app.args, &mut io::stderr().lock())
        }
        Command::Disnans(app) => {
            apps::run(apps::App::Disnans, &app.args, &mut io::stderr().lock())
        }
        Command::Guide => {
            // A reader which stops early (`| head`) is no failure
            let _ = io::Write::write_all(&mut io::stdout(), include_str!("guide.txt").as_bytes());
            ExitCode::SUCCESS
        }
        Command::Sync(args) => {
            // A question is asked only where it can be read and answered
            let interactive = io::stdin().is_terminal() && io::stderr().is_terminal();
            ExitCode::from(
                sync::run(
                    args,
                    &mut io::stdin().lock(),
                    interactive,
                    &mut io::stdout().lock(),
                    &mut io::stderr().lock(),
                )
                .await,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn detects_dev_dom_invocations_only() {
        assert!(is_dev_dom(&argv(&[
            "3pino-works",
            "dev",
            "pinohub",
            "dom",
            "p"
        ])));
        assert!(is_dev_dom(&argv(&["3pino-works", "dev", "disnans", "dom"])));
        assert!(!is_dev_dom(&argv(&[
            "3pino-works",
            "dev",
            "disnan",
            "dom",
            "html"
        ])));
        assert!(!is_dev_dom(&argv(&[
            "3pino-works",
            "dev",
            "pinohub",
            "eval",
            "1"
        ])));
        assert!(!is_dev_dom(&argv(&["3pino-works", "dev", "dom", "p"])));
        assert!(!is_dev_dom(&argv(&["3pino-works", "--help"])));
    }
}
