//! `3pino-works kakiume …` and `3pino-works disnans …`: the app's own command does the work, with the arguments as
//! they are given. Only its name and place are known here, so that whatever the installed version of an app can do
//! is run.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode};

/// Set for the app's command, whose guides then name their commands as `3pino-works …`.
const THROUGH: &str = "THREEPINO_WORKS_CLI";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum App {
    Kakiume,
    Disnans,
}

impl App {
    fn name(self) -> &'static str {
        match self {
            Self::Kakiume => "Kakiume",
            Self::Disnans => "Disnans",
        }
    }

    /// The program every version of the app has.
    fn main_program(self) -> &'static str {
        match self {
            Self::Kakiume => "kakiume-dict",
            Self::Disnans => "disnans",
        }
    }
}

/// The program which runs `args`, and what it is given.
fn invocation(app: App, args: &[OsString]) -> (&'static str, &[OsString]) {
    match (app, args.split_first()) {
        (App::Kakiume, Some((first, rest))) if first == "preview" => ("kakiume-preview", rest),
        _ => (app.main_program(), args),
    }
}

/// The absolute folders of `PATH`: a relative one would run whatever lies in the folder one stands in.
fn on_path(path: Option<&OsStr>) -> impl Iterator<Item = PathBuf> + '_ {
    path.into_iter()
        .flat_map(std::env::split_paths)
        .filter(|folder| folder.is_absolute())
}

/// Where the app's programs can be: its `.deb` puts them into /usr/bin, and `install.sh` of Kakiume's tar.gz into
/// ~/.local/bin, which is not on every `PATH`.
#[cfg(unix)]
fn folders(_app: App) -> Vec<PathBuf> {
    let path = std::env::var_os("PATH");
    let local = std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/bin"));
    on_path(path.as_deref())
        .chain([PathBuf::from("/usr/bin")])
        .chain(local)
        .collect()
}

/// Where the installer put the app, else `PATH`. Kakiume keeps its command line programs in `x64`, which is on no
/// `PATH`.
#[cfg(windows)]
fn folders(app: App) -> Vec<PathBuf> {
    let installed = match app {
        App::Kakiume => install_folder("kakiume-tool").map(|folder| folder.join("x64")),
        App::Disnans => install_folder("disnans"),
    };
    let path = std::env::var_os("PATH");
    installed
        .into_iter()
        .chain(on_path(path.as_deref()))
        .collect()
}

/// `InstallLocation` of the product's uninstall key, which the Tauri installer writes for this user or for the PC.
#[cfg(windows)]
fn install_folder(product: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
    };

    let wide = |text: &str| -> Vec<u16> { OsStr::new(text).encode_wide().chain([0]).collect() };
    let key = wide(&format!(
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{product}"
    ));
    let name = wide("InstallLocation");
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .find_map(|root| {
            let mut value = [0u16; 1024];
            let mut bytes = std::mem::size_of_val(&value) as u32;
            // SAFETY: the names end with 0, and `bytes` is the size of `value`
            let code = unsafe {
                RegGetValueW(
                    root,
                    key.as_ptr(),
                    name.as_ptr(),
                    RRF_RT_REG_SZ,
                    std::ptr::null_mut(),
                    value.as_mut_ptr().cast(),
                    &mut bytes,
                )
            };
            if code != ERROR_SUCCESS {
                return None;
            }
            let text = &value[..(bytes as usize / 2).min(value.len())];
            // The installer writes the folder in quotes
            let text: Vec<u16> = text
                .iter()
                .copied()
                .filter(|&unit| unit != 0 && unit != u16::from(b'"'))
                .collect();
            (!text.is_empty()).then(|| PathBuf::from(OsString::from_wide(&text)))
        })
}

fn find(folders: &[PathBuf], program: &str) -> Option<PathBuf> {
    let file = format!("{program}{}", std::env::consts::EXE_SUFFIX);
    folders
        .iter()
        .map(|folder| folder.join(&file))
        .find(|path| path.is_file())
}

/// Runs `command` in place of this process; returns only when it could not.
#[cfg(unix)]
fn hand_over(mut command: Command) -> io::Error {
    std::os::unix::process::CommandExt::exec(&mut command)
}

#[cfg(windows)]
fn hand_over(mut command: Command) -> io::Error {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;

    // Ctrl+C reaches both processes. This one stays until the app's command, which decides what it means, has ended
    unsafe extern "system" fn stay(_event: u32) -> i32 {
        1
    }
    // SAFETY: the handler only returns
    unsafe { SetConsoleCtrlHandler(Some(stay), 1) };
    match command.status() {
        Ok(status) => std::process::exit(status.code().unwrap_or(1)),
        Err(error) => error,
    }
}

pub fn run(app: App, args: &[OsString], stderr: &mut impl Write) -> ExitCode {
    let (program, args) = invocation(app, args);
    let folders = folders(app);
    let name = app.name();
    let Some(path) = find(&folders, program) else {
        let _ = if find(&folders, app.main_program()).is_some() {
            writeln!(stderr, "error: this {name} has no {program}. Update it on the アプリ page of Pinohub.")
        } else {
            writeln!(stderr, "error: {name} is not installed. Install it from the アプリ page of Pinohub.")
        };
        return ExitCode::FAILURE;
    };
    let mut command = Command::new(&path);
    command.args(args).env(THROUGH, "1");
    let error = hand_over(command);
    let _ = writeln!(stderr, "error: cannot run {}: {error}", path.display());
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::args::{Cli, Command as Action};
    use clap::Parser as _;

    fn words(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    /// What `3pino-works` is given after the app's name reaches the app, options and `--help` included.
    #[test]
    fn the_arguments_reach_the_app_as_they_are_given() {
        for args in [
            &[] as &[&str],
            &["--help"],
            &["-V"],
            &["help"],
            &["check", "--settings", "a b.jsonc"],
            &["preview", "--dark", "-o", "a.png"],
            &["--server", "http://127.0.0.1:1", "send", "--", "-x"],
        ] {
            for name in ["kakiume", "disnans"] {
                let line = words(&["3pino-works", name]).into_iter().chain(words(args));
                let given = match Cli::try_parse_from(line).unwrap().command {
                    Action::Kakiume(app) => app.args,
                    Action::Disnans(app) => app.args,
                    other => panic!("{other:?}"),
                };
                assert_eq!(given, words(args), "{name} {args:?}");
            }
        }
    }

    #[test]
    fn preview_is_a_program_of_its_own() {
        let args = words(&["preview", "-o", "a.png"]);
        assert_eq!(
            invocation(App::Kakiume, &args),
            ("kakiume-preview", &args[1..])
        );
        assert_eq!(invocation(App::Disnans, &args), ("disnans", &args[..]));
        let args = words(&["guide", "preview"]);
        assert_eq!(
            invocation(App::Kakiume, &args),
            ("kakiume-dict", &args[..])
        );
    }

    #[test]
    fn a_program_is_taken_from_the_first_folder_which_has_it() {
        let base = tempfile::tempdir().unwrap();
        let (first, second) = (base.path().join("a"), base.path().join("b"));
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        let file = format!("disnans{}", std::env::consts::EXE_SUFFIX);
        let folders = [first.clone(), second.clone()];
        assert_eq!(find(&folders, "disnans"), None);
        std::fs::write(second.join(&file), "").unwrap();
        assert_eq!(find(&folders, "disnans"), Some(second.join(&file)));
        std::fs::write(first.join(&file), "").unwrap();
        assert_eq!(find(&folders, "disnans"), Some(first.join(&file)));

        let path = std::env::join_paths([first.as_path(), std::path::Path::new("here")]).unwrap();
        assert_eq!(on_path(Some(&path)).collect::<Vec<_>>(), [first]);
    }
}
