//! A PC's part of the diagnostic log: the app, the tailnet and the server as the screen has them (`context`), the
//! extra screen (`display/diagnose.rs`), and the ends of the logs of the core, of the extra screen and of the virtual
//! driver. When the move of the old folders failed, the logs are read where they are (`data::layout`).

use super::masked;
use crate::display::{self, Display};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager, Wry};
use tauri_plugin_diag::{diag_log, DiagConfig, ExtraLog, ReportSection};

/// Read beyond a log's share and masked with it, so that a secret at the cut is whole when it is looked for.
const OVERLAP_BYTES: usize = 4 * 1024;
const DISPLAY_LOG_BYTES: usize = 48 * 1024;
const EARLIER_DISPLAY_LOG_BYTES: usize = 16 * 1024;
/// The extra screen's measurement: its summary is at the end.
const DISPLAY_MEASURE_BYTES: usize = 32 * 1024;
#[cfg(windows)]
const DRIVER_LOG_BYTES: usize = 16 * 1024;

/// A log file the report takes the end of.
struct Source {
    title: &'static str,
    path: PathBuf,
    bytes: usize,
}

pub fn hooks(config: DiagConfig<Wry>) -> DiagConfig<Wry> {
    let config = match crate::data::diag_logs_dir() {
        Some(dir) => config.logs_dir_override(dir),
        None => config,
    };
    config
        .server_url(|_| Some(crate::data::store::server_url()).filter(|url| !url.is_empty()))
        .proxy(|ctx| {
            ctx.app
                .try_state::<crate::server::ServerLink>()
                .and_then(|link| link.proxy_url())
        })
        .device_label(|_| Some(crate::device_name::shown()))
        .context(|ctx| Some(masked(&context(ctx.app))))
        .extra_logs(|_| extra_logs(&sources(), &masked))
        .extra_sections(|ctx| vec![sync(ctx.app), extra_screen(ctx.app)])
        .clear_extra(|_| clear(&sources()))
}

/// The OS's name and version, short: what the server is told (apps/versions.rs).
pub fn os_version() -> String {
    #[cfg(windows)]
    {
        // `ver` says "Microsoft Windows [Version 10.0.26100.4652]"
        let ver = os();
        match ver.trim_end_matches(']').rsplit_once(' ') {
            Some((_, n)) if n.starts_with(|c: char| c.is_ascii_digit()) => format!("Windows {n}"),
            _ => ver,
        }
    }
    #[cfg(not(windows))]
    os()
}

/// The OS's name and version, in one line.
fn os() -> String {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let ver = tauri_kit::session_end::output(
            std::process::Command::new("cmd.exe")
                .args(["/c", "ver"])
                .creation_flags(display::CREATE_NO_WINDOW),
        )
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
        if ver.is_empty() {
            "Windows".to_string()
        } else {
            ver
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|t| {
                t.lines()
                    .find_map(|l| l.strip_prefix("PRETTY_NAME="))
                    .map(|v| v.trim_matches('"').to_string())
            })
            .unwrap_or_else(|| std::env::consts::OS.to_string())
    }
}

fn context(app: &AppHandle) -> String {
    let layout = crate::data::layout();
    let settings = match &layout {
        Some(layout) if crate::data::store::settings_problem_in(layout).is_some() => "unreadable",
        _ => "ok",
    };
    let tailnet = app
        .try_state::<crate::tunnel::Tunnel>()
        .map(|tunnel| serde_json::to_value(tunnel.status()));
    let server = app
        .try_state::<crate::server::ServerLink>()
        .map(|link| serde_json::to_value(link.status()));
    format!(
        "os release: {}\ndata: {}\nsettings.jsonc: {settings}\ntailnet: {}\nserver: {}",
        os(),
        layout.map_or_else(|| "(none)".into(), |l| l.describe()),
        state_text(tailnet),
        state_text(server),
    )
}

/// A state as the screen has it, without the sign-in link: whoever opens it takes this device into their tailnet.
fn state_text(state: Option<serde_json::Result<serde_json::Value>>) -> String {
    let mut state = match state {
        None => return "not started".into(),
        Some(Err(e)) => return format!("failed: {e}"),
        Some(Ok(state)) => state,
    };
    if let Some(url) = state.get_mut("authUrl") {
        if url.as_str().is_some_and(|url| !url.is_empty()) {
            *url = "(sign-in needed)".into();
        }
    }
    serde_json::to_string_pretty(&state).unwrap_or_else(|e| format!("failed: {e}"))
}

/// Pinohub Sync's folders: states and counts, without their names.
fn sync(app: &AppHandle) -> ReportSection {
    ReportSection {
        title: "sync".into(),
        body: masked(&crate::sync::diagnose(app)),
    }
}

/// The extra screen's state and Windows' word about the graphics. Blocks (some seconds; at most about a minute).
fn extra_screen(app: &AppHandle) -> ReportSection {
    let mut body = String::new();
    match app.try_state::<Display>() {
        Some(state) => display::diagnose::report(state.inner(), &mut body),
        None => body.push_str("not started\n"),
    }
    ReportSection {
        title: "extra screen".into(),
        body: masked(&body),
    }
}

fn sources() -> Vec<Source> {
    let mut sources: Vec<Source> = crate::tunnel::log_files()
        .into_iter()
        .map(|(title, path, bytes)| Source { title, path, bytes })
        .collect();
    if let Some(layout) = crate::data::layout() {
        let current = layout.display_log();
        sources.push(Source {
            title: "display log: before",
            path: current.with_file_name("display.prev.log"),
            bytes: EARLIER_DISPLAY_LOG_BYTES,
        });
        sources.push(Source {
            title: "display log",
            path: current,
            bytes: DISPLAY_LOG_BYTES,
        });
        sources.push(Source {
            title: "display measurement",
            path: layout.display_measure_log(),
            bytes: DISPLAY_MEASURE_BYTES,
        });
    }
    sources
}

/// One log as the report takes it: masked, and cut to its size by the plugin.
fn inline(title: &str, text: &str, bytes: usize, mask: &dyn Fn(&str) -> String) -> ExtraLog {
    ExtraLog::Inline {
        title: title.into(),
        content: mask(text),
        max_bytes: Some(bytes),
    }
}

/// The end of a log, with a little more than its share, from a whole line (empty when there is no file).
fn tail(source: &Source) -> String {
    match diag_log::store::read_file_tail(&source.path, source.bytes + OVERLAP_BYTES) {
        // A file emptied under a program that writes it on starts with NULs
        Ok(text) => text.replace('\0', ""),
        Err(e) => format!("(read failed: {e})"),
    }
}

/// The ends of the logs; one that is not there or empty is left out.
fn extra_logs(sources: &[Source], mask: &dyn Fn(&str) -> String) -> Vec<ExtraLog> {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut logs: Vec<ExtraLog> = sources
        .iter()
        .filter_map(|source| {
            let text = tail(source);
            (!text.trim().is_empty()).then(|| inline(source.title, &text, source.bytes, mask))
        })
        .collect();
    #[cfg(windows)]
    if let Some(text) = display::diagnose::driver_log() {
        logs.push(inline(
            "virtual driver log (not its debug lines)",
            &text,
            DRIVER_LOG_BYTES,
            mask,
        ));
    }
    logs
}

/// The delete button: the earlier runs' files are removed, the ones in use emptied. What only an administrator can
/// write (the elevated core's, the virtual driver's) stays.
fn clear(sources: &[Source]) {
    for source in sources {
        if is_earlier(&source.path) {
            let _ = std::fs::remove_file(&source.path);
        } else if source.path.is_file() {
            let _ = std::fs::OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&source.path);
        }
    }
}

fn is_earlier(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.ends_with(".prev.log"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diag::mask::mask;
    use tauri_plugin_diag::{ReportInput, ReportMeta};

    /// What the hooks mask with, for a run that has used `secrets`.
    fn hiding(secrets: &[String]) -> impl Fn(&str) -> String + '_ {
        move |text| mask(text, secrets, &[])
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pinohub-diag-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn report(logs: Vec<ExtraLog>, context: String) -> String {
        let meta = ReportMeta::new("pinohub", "Pinohub", "0.0.0", "linux", "Linux");
        let mut input = ReportInput::new(meta);
        input.context = Some(context);
        input.extra_logs = logs;
        diag_log::build_report(input).unwrap().text
    }

    #[test]
    fn no_secret_of_the_core_reaches_the_report() {
        let dir = temp("secrets");
        let path = dir.join("core.log");
        // An auth key of another control server (no known format), the API's secret, keys and links
        std::fs::write(
            &path,
            "INFO start with 7f3a9c0d11e2b4aa5566 and api 9d8e7f6a5b4c3d2e\n\
             INFO tailscale: authenticate at https://login.tailscale.com/a/1a2b3c4d5e6f\n\
             INFO tailscale: or https://hs.example/register/nodekey:aa11bb22cc33\n\
             INFO magicsock: privkey:deadbeefdeadbeef nodekey:feedfacefeedface tskey-auth-kABCDEF123-XYZ\n\
             INFO {\"secret\":\"in-the-config-42\"}\n\
             INFO outbound/direct: connection to example.com:443\n",
        )
        .unwrap();
        let sources = [Source {
            title: "core log",
            path,
            bytes: 64 * 1024,
        }];
        let secrets = vec![
            "7f3a9c0d11e2b4aa5566".to_owned(),
            "9d8e7f6a5b4c3d2e".to_owned(),
        ];
        let text = report(extra_logs(&sources, &hiding(&secrets)), String::new());
        for secret in [
            "7f3a9c0d11e2b4aa5566",
            "9d8e7f6a5b4c3d2e",
            "1a2b3c4d5e6f",
            "aa11bb22cc33",
            "deadbeefdeadbeef",
            "feedfacefeedface",
            "kABCDEF123",
            "in-the-config-42",
        ] {
            assert!(!text.contains(secret), "{secret} in:\n{text}");
        }
        assert!(text.contains("===== core log ====="));
        assert!(text.contains("connection to example.com:443"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_log_that_is_not_there_is_left_out_and_a_long_one_keeps_its_end() {
        let dir = temp("tail");
        let long = dir.join("core.log");
        std::fs::write(
            &long,
            format!("{}the last line\n", "old line\n".repeat(1000)),
        )
        .unwrap();
        let sources = [
            Source {
                title: "missing",
                path: dir.join("none.log"),
                bytes: 1024,
            },
            Source {
                title: "long",
                path: long,
                bytes: 100,
            },
        ];
        let text = report(extra_logs(&sources, &hiding(&[])), String::new());
        assert!(!text.contains("missing"));
        assert!(text.contains("the last line"));
        assert!(text.matches("old line").count() < 12, "{text}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_secret_at_the_cut_of_a_log_is_masked_whole() {
        let dir = temp("cut");
        let path = dir.join("core.log");
        // The log's share of the file begins in the middle of the secret
        let body = format!(
            "{}key is SECRET-0123456789 here\n{}\n",
            "old line\n".repeat(1000),
            "z".repeat(80)
        );
        std::fs::write(&path, body).unwrap();
        let sources = [Source {
            title: "core log",
            path,
            bytes: 116,
        }];
        let secrets = ["SECRET-0123456789".to_owned()];
        let text = report(extra_logs(&sources, &hiding(&secrets)), String::new());
        assert!(!text.contains("456789"), "{text}");
        assert!(text.contains(&"z".repeat(80)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_sign_in_link_is_not_in_the_state() {
        let state =
            serde_json::json!({ "state": "login", "authUrl": "https://c.example/x/token123" });
        let text = state_text(Some(Ok(state)));
        assert!(!text.contains("token123"), "{text}");
        assert!(text.contains("(sign-in needed)"));
        assert_eq!(state_text(None), "not started");
    }

    #[test]
    fn delete_empties_the_logs_in_use_and_removes_the_earlier_ones() {
        let dir = temp("clear");
        let current = dir.join("core.log");
        let earlier = dir.join("core.prev.log");
        std::fs::write(&current, "now\n").unwrap();
        std::fs::write(&earlier, "before\n").unwrap();
        let source = |path: &PathBuf| Source {
            title: "log",
            path: path.clone(),
            bytes: 1024,
        };
        clear(&[
            source(&current),
            source(&earlier),
            source(&dir.join("x.log")),
        ]);
        assert_eq!(std::fs::read_to_string(&current).unwrap(), "");
        assert!(!earlier.exists());
        assert!(!dir.join("x.log").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
