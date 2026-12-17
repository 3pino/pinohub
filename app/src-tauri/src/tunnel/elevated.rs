//! Windows: the core with a tun device needs an administrator. The user approves once (UAC); after that the core
//! starts and stops without asking again, as a scheduled task that runs with the highest privilege (docs/tunnel.md,
//! "PC").
//!
//! What the approval sets up, all under `%ProgramData%\Pinohub\core\` (writable by administrators only, readable by
//! the user):
//!
//! - `pinohub-core.exe`: a copy of the core. The task runs this, not the one in the user's own folders, so a program
//!   of the user cannot swap what runs with the privilege.
//! - `config.json`, `setup.json`: the core's config (the ports and the secret are fixed in it) and what it was made
//!   from. The user cannot change them either; a changed option (the node's name, the auth key, ...) or a new core
//!   needs the approval again (`fingerprint`).
//! - `state\`: the node's state (the node's key): administrators only.
//! - the tasks `Pinohub Core` (runs the core; no trigger), `Pinohub Core Stop` (ends it) and `Pinohub Core Dns`
//!   (runs `dns.ps1`: the tailnet's name becomes the DNS suffix of the tun device, so that a short name such as
//!   `host` finds `host.<tailnet>`; the script asks the core for the name itself, it takes nothing from the user).
//!   The user may only start them (read and execute), never change them: that is what keeps the privilege from
//!   being the user's.
//!
//! The scripts here are text for PowerShell, made on every OS so that they are tested everywhere; only running them
//! is Windows.

// Only Windows runs them
#![cfg_attr(not(windows), allow(dead_code))]

use super::Options;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const TASK: &str = "Pinohub Core";
pub const TASK_STOP: &str = "Pinohub Core Stop";
pub const TASK_DNS: &str = "Pinohub Core Dns";
/// Bump it when what the approval sets up changes: the setup is made again.
const SETUP_VERSION: u32 = 2;

/// What `Pinohub Core Dns` runs (PowerShell, ASCII only). The name comes from the peers the core lists (the one
/// most of them share), and must look like a DNS name.
const DNS_SCRIPT: &str = r#"$ErrorActionPreference = 'Stop'
$dir = Split-Path -Parent $MyInvocation.MyCommand.Path
$setup = Get-Content -LiteralPath (Join-Path $dir 'setup.json') -Raw | ConvertFrom-Json
$env:BOX_API_URL = '127.0.0.1:' + $setup.apiPort
$env:BOX_API_SECRET = $setup.secret
$exe = Join-Path $dir 'pinohub-core.exe'
for ($i = 0; $i -lt 10; $i++) {
  $names = @(& $exe api tailscale peer list 2>$null | ForEach-Object { ($_ -split "\t")[0] } | Where-Object { $_ -match '^[a-z0-9-]+(\.[a-z0-9-]+)+$' })
  $suffix = $names | ForEach-Object { $_.Substring($_.IndexOf('.') + 1) } | Where-Object { $_.Contains('.') } | Group-Object | Sort-Object Count -Descending | Select-Object -First 1 -ExpandProperty Name
  $found = Get-DnsClient -InterfaceAlias 'pinohub' -ErrorAction SilentlyContinue
  if ($suffix -and $found) {
    if ($found.ConnectionSpecificSuffix -ne $suffix) { Set-DnsClient -InterfaceAlias 'pinohub' -ConnectionSpecificSuffix $suffix }
    exit 0
  }
  Start-Sleep -Seconds 2
}
exit 1
"#;

/// The folder the approval sets up.
#[derive(Debug, Clone)]
pub struct Layout {
    pub dir: PathBuf,
    pub exe: PathBuf,
    pub setup: PathBuf,
    pub state: PathBuf,
    pub log: PathBuf,
}

impl Layout {
    pub fn new(program_data: &Path) -> Self {
        let dir = program_data.join("Pinohub").join("core");
        Self {
            exe: dir.join("pinohub-core.exe"),
            setup: dir.join("setup.json"),
            state: dir.join("state"),
            log: dir.join("core.log"),
            dir,
        }
    }

    pub fn current() -> Option<Self> {
        std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .map(|p| Self::new(&p))
    }
}

/// What `setup.json` holds: what the elevated core was set up with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub fingerprint: String,
    pub proxy_port: u16,
    pub api_port: u16,
    pub secret: String,
}

/// The setup in place, if any.
pub fn installed(layout: &Layout) -> Option<Installed> {
    let text = std::fs::read_to_string(&layout.setup).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn file_hash(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// What the setup depends on. When it differs from the installed one, the approval is needed again.
pub fn fingerprint(core_hash: &str, o: &Options, node: &str) -> String {
    let text = format!(
        "{SETUP_VERSION}\n{core_hash}\n{node}\n{}\n{}",
        o.auth_key, o.control_url
    );
    hex(&Sha256::digest(text.as_bytes()))
}

/// A PowerShell string in single quotes.
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// Who the tasks are for: `whoami /user /fo csv /nh` gives `"DOMAIN\name","S-1-5-21-…"`.
pub fn parse_whoami(text: &str) -> Option<(String, String)> {
    let line = text.lines().find(|l| l.contains("S-1-"))?;
    let mut parts = line.trim().split("\",\"");
    let name = parts.next()?.trim_start_matches('"').to_owned();
    let sid = parts.next()?.trim_end_matches('"').trim().to_owned();
    (!name.is_empty() && sid.starts_with("S-1-")).then_some((name, sid))
}

/// What the elevated script needs.
pub struct Setup<'a> {
    pub layout: &'a Layout,
    /// `DOMAIN\name` and the SID of the user the approval is for.
    pub user: &'a str,
    pub sid: &'a str,
    /// The core in the app's own folder.
    pub source: &'a Path,
    /// The node's state the user's core had (`<config>\tunnel\tailscale`): copied, so the node stays the same.
    pub old_state: &'a Path,
    pub config_json: &'a str,
    pub setup_json: &'a str,
}

fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn script_head(layout: &Layout) -> String {
    format!(
        r"$ErrorActionPreference = 'Stop'
$log = Join-Path $env:TEMP 'pinohub-setup.log'
Remove-Item -LiteralPath $log -ErrorAction SilentlyContinue
$dir = {dir}
$exe = {exe}
$name = {task}
$stopName = {stop}
$dnsName = {dns}
# The file of a process that ended is let go a little later: wait until none of the core runs
function Stop-Core {{
  Stop-ScheduledTask -TaskName $name -ErrorAction SilentlyContinue
  for ($i = 0; $i -lt 30; $i++) {{
    $running = @(Get-Process -Name 'pinohub-core' -ErrorAction SilentlyContinue | Where-Object {{ $_.Path -eq $exe }})
    if ($running.Count -eq 0) {{ Start-Sleep -Milliseconds 500; return }}
    $running | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 500
  }}
  throw 'the core did not stop'
}}
function Copy-Retry($from, $to) {{
  for ($i = 0; ; $i++) {{
    try {{ Copy-Item -LiteralPath $from -Destination $to -Force -ErrorAction Stop; return }}
    catch {{ if ($i -ge 20) {{ throw }}; Start-Sleep -Milliseconds 500 }}
  }}
}}
function Lock($path, $extra) {{
  $args2 = @($path, '/inheritance:r', '/grant:r', '*S-1-5-18:(OI)(CI)F', '*S-1-5-32-544:(OI)(CI)F') + $extra
  & icacls.exe @args2 | Out-Null
  if ($LASTEXITCODE -ne 0) {{ throw ('icacls failed: ' + $path) }}
}}
",
        dir = quote(&layout.dir.to_string_lossy()),
        exe = quote(&layout.exe.to_string_lossy()),
        task = quote(TASK),
        stop = quote(TASK_STOP),
        dns = quote(TASK_DNS),
    )
}

/// The script that sets everything up (runs elevated).
pub fn install_script(s: &Setup) -> String {
    let mut out = script_head(s.layout);
    out.push_str(&format!(
        r#"$user = {user}
$sid = {sid}
$source = {source}
$oldState = {old}
$dnsScript = {dns_script}
$parent = Split-Path -Parent $dir
try {{
  Stop-Core
  New-Item -ItemType Directory -Force -Path $dir | Out-Null
  Lock $parent @("*${{sid}}:(OI)(CI)RX")
  Lock $dir @("*${{sid}}:(OI)(CI)RX")
  Copy-Retry $source $exe
  $state = Join-Path $dir 'state'
  if (-not (Test-Path -LiteralPath $state)) {{
    New-Item -ItemType Directory -Path $state | Out-Null
    Lock $state @()
    if (Test-Path -LiteralPath $oldState) {{ Copy-Item -Path (Join-Path $oldState '*') -Destination $state -Recurse -Force }}
  }}
  [IO.File]::WriteAllBytes((Join-Path $dir 'config.json'), [Convert]::FromBase64String({config}))
  [IO.File]::WriteAllBytes((Join-Path $dir 'setup.json'), [Convert]::FromBase64String({setup}))
  [IO.File]::WriteAllBytes((Join-Path $dir 'dns.ps1'), [Convert]::FromBase64String($dnsScript))
  $args1 = 'run -c "' + (Join-Path $dir 'config.json') + '" -D "' + $dir + '"'
  $action = New-ScheduledTaskAction -Execute $exe -Argument $args1 -WorkingDirectory $dir
  $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType S4U -RunLevel Highest
  $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew
  Register-ScheduledTask -TaskName $name -Action $action -Principal $principal -Settings $settings -Force | Out-Null
  # What ends the core: the user may only start it (the task's own list: administrators and the system change it)
  $stopAction = New-ScheduledTaskAction -Execute (Join-Path $env:SystemRoot 'System32\schtasks.exe') -Argument ('/End /TN "' + $name + '"')
  $stopPrincipal = New-ScheduledTaskPrincipal -UserId 'SYSTEM' -LogonType ServiceAccount -RunLevel Highest
  Register-ScheduledTask -TaskName $stopName -Action $stopAction -Principal $stopPrincipal -Settings $settings -Force | Out-Null
  # What sets the tun device's DNS suffix: the system runs the script of the folder the user cannot write
  $dnsAction = New-ScheduledTaskAction -Execute (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') -Argument ('-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "' + (Join-Path $dir 'dns.ps1') + '"')
  Register-ScheduledTask -TaskName $dnsName -Action $dnsAction -Principal $stopPrincipal -Settings $settings -Force | Out-Null
  $service = New-Object -ComObject 'Schedule.Service'
  $service.Connect()
  foreach ($n in @($name, $stopName, $dnsName)) {{
    $service.GetFolder('\').GetTask($n).SetSecurityDescriptor("D:(A;;FA;;;BA)(A;;FA;;;SY)(A;;FRFX;;;$sid)", 0)
  }}
}} catch {{
  ($_ | Out-String) | Set-Content -LiteralPath $log -Encoding UTF8
  exit 1
}}
exit 0
"#,
        user = quote(s.user),
        sid = quote(s.sid),
        source = quote(&s.source.to_string_lossy()),
        old = quote(&s.old_state.to_string_lossy()),
        dns_script = quote(&b64(DNS_SCRIPT.as_bytes())),
        config = quote(&b64(s.config_json.as_bytes())),
        setup = quote(&b64(s.setup_json.as_bytes())),
    ));
    out
}

/// The script that takes it all away (runs elevated).
pub fn remove_script(layout: &Layout) -> String {
    let mut out = script_head(layout);
    out.push_str(
        r"try {
  Stop-Core
  Unregister-ScheduledTask -TaskName $name -Confirm:$false -ErrorAction SilentlyContinue
  Unregister-ScheduledTask -TaskName $stopName -Confirm:$false -ErrorAction SilentlyContinue
  Unregister-ScheduledTask -TaskName $dnsName -Confirm:$false -ErrorAction SilentlyContinue
  if (Test-Path -LiteralPath $dir) { Remove-Item -LiteralPath $dir -Recurse -Force }
} catch {
  ($_ | Out-String) | Set-Content -LiteralPath $log -Encoding UTF8
  exit 1
}
exit 0
",
    );
    out
}

/// Stops the OS's Tailscale (it is not disabled: it starts again at the next boot).
pub fn stop_os_tailscale_script() -> String {
    String::from(
        r"$ErrorActionPreference = 'Stop'
$log = Join-Path $env:TEMP 'pinohub-setup.log'
Remove-Item -LiteralPath $log -ErrorAction SilentlyContinue
try {
  Stop-Service -Name 'Tailscale' -Force
} catch {
  ($_ | Out-String) | Set-Content -LiteralPath $log -Encoding UTF8
  exit 1
}
exit 0
",
    )
}

/// A script as UTF-16 base64: what `powershell -EncodedCommand` reads.
pub fn encode_command(script: &str) -> String {
    let bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    b64(&bytes)
}

/// The script that runs `inner` elevated (UAC asks the user once) and returns its exit code; 2 when the user said no.
/// The inner script goes as one argument of the elevated PowerShell (not a file the user's programs could change).
/// One line and no double quote, so that it can be an argument of `powershell -Command` as it is (a command line
/// takes 32767 characters, and `-EncodedCommand`'s UTF-16 would use up half of them).
pub fn launcher(inner: &str) -> String {
    format!(
        concat!(
            "$b = '{}'; ",
            "$c = '& ([scriptblock]::Create([Text.Encoding]::UTF8.GetString([Convert]::FromBase64String(''' + $b + '''))))'; ",
            "$a = @('-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command', $c); ",
            "try {{ $p = Start-Process -FilePath 'powershell.exe' -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList $a }} catch {{ exit 2 }}; ",
            "exit $p.ExitCode"
        ),
        b64(inner.as_bytes())
    )
}

pub fn start_script() -> String {
    format!("Start-ScheduledTask -TaskName {}", quote(TASK))
}

pub fn stop_script() -> String {
    format!("Start-ScheduledTask -TaskName {}", quote(TASK_STOP))
}

pub fn dns_script() -> String {
    format!("Start-ScheduledTask -TaskName {}", quote(TASK_DNS))
}

pub fn state_script() -> String {
    format!(
        "$t = Get-ScheduledTask -TaskName {} -ErrorAction SilentlyContinue; if ($t) {{ $t.State.ToString() }} else {{ 'Missing' }}",
        quote(TASK)
    )
}

#[cfg(windows)]
mod run {
    use std::os::windows::process::CommandExt;
    use std::process::Output;

    /// Runs a PowerShell script (no window); the output when it ran.
    pub fn powershell(script: &str) -> std::io::Result<Output> {
        std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-EncodedCommand",
                &super::encode_command(script),
            ])
            .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
            .stdin(std::process::Stdio::null())
            .output()
    }

    /// The same, for a script that is a line without double quotes (as it is, `-Command`).
    pub fn powershell_line(script: &str) -> std::io::Result<Output> {
        std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                script,
            ])
            .creation_flags(0x0800_0000)
            .stdin(std::process::Stdio::null())
            .output()
    }

    pub fn whoami() -> std::io::Result<Output> {
        std::process::Command::new("whoami.exe")
            .args(["/user", "/fo", "csv", "/nh"])
            .creation_flags(0x0800_0000)
            .output()
    }
}

/// Runs `inner` elevated. The error is what to tell the user.
#[cfg(windows)]
pub fn run_elevated(inner: &str) -> Result<(), String> {
    let out = run::powershell_line(&launcher(inner))
        .map_err(|e| format!("PowerShell を起動できません（{e}）"))?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(2) => Err("管理者権限が得られませんでした".into()),
        code => {
            let said = std::fs::read_to_string(std::env::temp_dir().join("pinohub-setup.log"))
                .unwrap_or_default();
            let said = said.trim();
            let said = if said.is_empty() {
                String::from_utf8_lossy(&out.stderr).trim().to_owned()
            } else {
                said.to_owned()
            };
            let said: String = said.chars().take(400).collect();
            Err(format!(
                "設定に失敗しました（終了コード {}）{said}",
                code.unwrap_or(-1)
            ))
        }
    }
}

#[cfg(windows)]
pub fn identity() -> Result<(String, String), String> {
    let out = run::whoami().map_err(|e| e.to_string())?;
    parse_whoami(&String::from_utf8_lossy(&out.stdout))
        .ok_or_else(|| "利用者を確認できません".to_owned())
}

/// Whether the service of that name is running (`sc query` needs no privilege).
#[cfg(windows)]
pub fn service_running(name: &str) -> bool {
    let mut cmd = std::process::Command::new("sc.exe");
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.args(["query", name])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("RUNNING"))
        .unwrap_or(false)
}

/// Starts the task (the core runs elevated).
#[cfg(windows)]
pub fn start() -> Result<(), String> {
    let out = run::powershell(&start_script()).map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr)
            .trim()
            .chars()
            .take(300)
            .collect())
    }
}

/// Asks the dns task to set the DNS suffix of the tun device (it runs in the background and ends by itself).
#[cfg(windows)]
pub fn set_dns_suffix() {
    let _ = run::powershell(&dns_script());
}

/// Asks the stop task to end the core. Does not wait for it.
#[cfg(windows)]
pub fn stop() {
    let _ = run::powershell(&stop_script());
}

/// The task's state: `Running`, `Ready`, `Missing`, ...
#[cfg(windows)]
pub fn state() -> String {
    run::powershell(&state_script())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> Layout {
        Layout::new(Path::new(r"C:\ProgramData"))
    }

    #[test]
    fn the_folder_is_under_program_data() {
        let l = layout();
        assert!(
            l.exe.to_string_lossy().ends_with("core/pinohub-core.exe")
                || l.exe.to_string_lossy().ends_with(r"core\pinohub-core.exe")
        );
        assert_eq!(l.state.file_name().unwrap(), "state");
    }

    #[test]
    fn who_is_read_from_whoami() {
        let text = "\"DESKTOP-ABC\\san3p\",\"S-1-5-21-111-222-333-1001\"\r\n";
        assert_eq!(
            parse_whoami(text),
            Some((
                "DESKTOP-ABC\\san3p".into(),
                "S-1-5-21-111-222-333-1001".into()
            ))
        );
        assert_eq!(parse_whoami("nothing"), None);
    }

    #[test]
    fn quoting_survives_an_apostrophe() {
        assert_eq!(quote("O'Brien"), "'O''Brien'");
    }

    #[test]
    fn the_fingerprint_changes_with_what_the_setup_depends_on() {
        let o = Options::default();
        let base = fingerprint("aa", &o, "n");
        assert_eq!(base, fingerprint("aa", &o, "n"));
        assert_ne!(base, fingerprint("bb", &o, "n"));
        assert_ne!(base, fingerprint("aa", &o, "m"));
        let keyed = Options {
            auth_key: "tskey-x".into(),
            ..Options::default()
        };
        assert_ne!(base, fingerprint("aa", &keyed, "n"));
        // A choice that does not reach the core's config does not need the approval again
        let named = Options {
            tun: true,
            ..Options::default()
        };
        assert_eq!(base, fingerprint("aa", &named, "n"));
    }

    #[test]
    fn the_install_script_carries_what_it_needs_and_locks_the_folders() {
        let l = layout();
        let script = install_script(&Setup {
            layout: &l,
            user: r"PC\o'neil",
            sid: "S-1-5-21-1-2-3-1001",
            source: Path::new(r"C:\Program Files\Pinohub\pinohub-core.exe"),
            old_state: Path::new(r"C:\Users\o'neil\AppData\Roaming\pinohub\tunnel\tailscale"),
            config_json: r#"{"a":1}"#,
            setup_json: r#"{"b":2}"#,
        });
        assert!(script.contains(r"'PC\o''neil'"));
        assert!(script.contains("S-1-5-21-1-2-3-1001"));
        // The user may read the folder, never write it; only administrators and the system own the state
        assert!(script.contains("(OI)(CI)RX"));
        assert!(script.contains("Lock $state @()"));
        // The user can start the tasks (read and execute) but not change them
        assert!(script.contains("(A;;FRFX;;;$sid)"));
        assert!(!script.contains("(A;;FA;;;$sid)"));
        assert!(script.contains("-RunLevel Highest"));
        // The config reaches the script as base64, not as text to be quoted
        assert!(script.contains(&b64(br#"{"a":1}"#)));
        assert!(!script.contains(r#"{"a":1}"#));
    }

    #[test]
    fn the_dns_task_is_set_up_and_takes_nothing_from_the_user() {
        let l = layout();
        let script = install_script(&Setup {
            layout: &l,
            user: r"PC\u",
            sid: "S-1-5-21-1-2-3-1001",
            source: Path::new(r"C:\a\pinohub-core.exe"),
            old_state: Path::new(r"C:\a\tailscale"),
            config_json: "{}",
            setup_json: "{}",
        });
        assert!(script.contains(&b64(DNS_SCRIPT.as_bytes())));
        assert!(script.contains("Register-ScheduledTask -TaskName $dnsName"));
        assert!(script.contains("@($name, $stopName, $dnsName)"));
        assert!(remove_script(&l).contains("Unregister-ScheduledTask -TaskName $dnsName"));
        assert!(dns_script().contains("Pinohub Core Dns"));
        // Only what the core lists, and a name that looks like a DNS name; nothing comes in from outside
        assert!(DNS_SCRIPT.is_ascii());
        assert!(DNS_SCRIPT.contains("peer list"));
        assert!(DNS_SCRIPT.contains("Set-DnsClient -InterfaceAlias 'pinohub'"));
        assert!(!DNS_SCRIPT.contains("$args"));
    }

    #[test]
    fn the_scripts_wait_for_the_core_to_let_go_of_its_file() {
        let l = layout();
        let script = install_script(&Setup {
            layout: &l,
            user: r"PC\u",
            sid: "S-1-5-21-1-2-3-1001",
            source: Path::new(r"C:\a\pinohub-core.exe"),
            old_state: Path::new(r"C:\a\tailscale"),
            config_json: "{}",
            setup_json: "{}",
        });
        // Not a bare Copy-Item: the copy is tried again while the file is still held
        assert!(script.contains("Copy-Retry $source $exe"));
        assert!(!script.contains("  Copy-Item -LiteralPath $source"));
        assert!(script.contains("throw 'the core did not stop'"));
    }

    #[test]
    fn the_os_tailscale_is_stopped_not_disabled() {
        let s = stop_os_tailscale_script();
        assert!(!s.contains("Disabled"));
        assert!(s.contains("Stop-Service -Name 'Tailscale'"));
        // The reason for a failure is left where run_elevated reads it
        assert!(s.contains("pinohub-setup.log"));
    }

    #[test]
    fn the_launcher_hides_the_script_in_one_argument() {
        let inner = "Write-Output 'hi'";
        let outer = launcher(inner);
        assert!(outer.contains("-Verb RunAs"));
        assert!(outer.contains(&b64(inner.as_bytes())));
        // One line, no double quote: it is an argument of `-Command` as it is
        assert!(!outer.contains('"') && !outer.contains('\n'));
        // `-EncodedCommand` is UTF-16LE base64
        let enc = encode_command("a");
        assert_eq!(enc, "YQA=");
    }

    #[test]
    fn the_scripts_are_short_enough_for_a_command_line() {
        let l = layout();
        // The real config is about 2 KB; this is five times that
        let big = "x".repeat(10_000);
        let inner = install_script(&Setup {
            layout: &l,
            user: r"DOMAIN\someone",
            sid: "S-1-5-21-1111111111-2222222222-3333333333-1001",
            source: Path::new(r"C:\Users\someone\AppData\Local\Pinohub\pinohub-core.exe"),
            old_state: Path::new(r"C:\Users\someone\AppData\Roaming\pinohub\tunnel\tailscale"),
            config_json: &big,
            setup_json: "{}",
        });
        // CreateProcess takes 32767 characters
        assert!(launcher(&inner).len() < 30_000);
    }
}
