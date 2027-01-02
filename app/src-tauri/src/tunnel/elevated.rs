//! Windows: the core with a tun device needs an administrator. The user approves once (UAC); after that the core
//! starts and stops without asking again, as a scheduled task that runs with the highest privilege (development/tunnel.md,
//! "PC").
//!
//! What the approval sets up, all under `%ProgramData%\Pinohub\core\` (writable by administrators only, readable by
//! the user):
//!
//! - `pinohub-core.exe`: a copy of the core. The task runs this, not the one in the user's own folders, so a program
//!   of the user cannot swap what runs with the privilege.
//! - `config.json`, `setup.json`: the core's config (the ports and the secret are fixed in it) and what it was made
//!   from. The user cannot change them either, so a changed option (the node's name, the auth key, ...) or a new
//!   core needs the approval again (`fingerprint`, `choose`).
//! - `state\`: the node's state (the node's key): administrators only.
//! - `logins.json`: who is logged in at each node of that state (node and login, nothing else of it), which the DNS
//!   task writes: mouse and keyboard sharing must know this node's user, and the core's API does not say it.
//! - `run-core.cmd`: what the task `Pinohub Core` runs, with `cmd.exe /d` (without it `cmd.exe` first runs the
//!   `AutoRun` command of the user's own registry, with the task's privilege). It starts the core and keeps what the core says on stderr in
//!   `core.stderr.log` (a task drops it), and sets the last run's `core.log` and `core.stderr.log` aside as `.prev`.
//! - `stop-core.ps1`: what the task `Pinohub Core Stop` runs. Ending the task ends `run-core.cmd` only, the core it
//!   started goes on: the script ends the core first, then the task.
//! - the tasks `Pinohub Core` (runs `run-core.cmd`; no trigger), `Pinohub Core Stop` (ends it) and `Pinohub Core Dns`
//!   (runs `dns.ps1`: writes `logins.json`, then the tailnet's name becomes the DNS suffix of the tun device, so that
//!   a short name such as `host` finds `host.<tailnet>`; the script asks the core for the name itself, it takes
//!   nothing from the user).
//!   The user may only start them (read and execute), never change them: that is what keeps the privilege from
//!   being the user's.
//!
//! The scripts here are text for PowerShell, made on every OS so that they are tested everywhere; only running them
//! is Windows.

#![cfg_attr(not(windows), allow(dead_code))]

use super::Options;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const TASK: &str = "Pinohub Core";
pub const TASK_STOP: &str = "Pinohub Core Stop";
pub const TASK_DNS: &str = "Pinohub Core Dns";
/// Bump it when what the approval sets up changes: the setup is made again.
const SETUP_VERSION: u32 = 7;
/// The setup before the task wrote who the user is (`logins.json`). Only a PC which controls another device needs
/// that (share/devices.rs): on any other this setup is as good as the current one.
const WITHOUT_LOGINS: u32 = 6;
// A new `SETUP_VERSION` decides again whom an older one serves
const _: () = assert!(SETUP_VERSION == WITHOUT_LOGINS + 1);
/// The oldest `SETUP_VERSION` whose elevated core goes on until the user approves again (`Choice::Outdated`). Raise it
/// (and `SETUP_VERSION`) when this app no longer works with what an older one set up (the config, the core's API), or
/// when an older elevated core must not run any more (a security fix).
const OLDEST_USABLE_SETUP: u32 = 5;

pub const DECLINED: &str = "管理者権限が得られませんでした";

/// PowerShell, for the scripts that run elevated: a folder that only administrators and the system change, whoever
/// made it before (the owner and the whole list of permissions are replaced; `$inherit`: the readers read what is in
/// it as well). `%ProgramData%\Pinohub`, which both approvals (the tailnet, the extra monitor) put their folders in,
/// would otherwise keep `%ProgramData%`'s own permissions, which let every user write.
pub(crate) const PROTECT_FOLDER: &str = r"function Set-ProtectedFolder($path, $readers, $inherit) {
  $admin = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-544')
  $all = [Security.AccessControl.InheritanceFlags]'ContainerInherit,ObjectInherit'
  $acl = [Security.AccessControl.DirectorySecurity]::new()
  $acl.SetOwner($admin)
  $acl.SetAccessRuleProtection($true, $false)
  foreach ($id in @($admin, [Security.Principal.SecurityIdentifier]::new('S-1-5-18'))) {
    $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($id, 'FullControl', $all, 'None', 'Allow'))
  }
  # OWNER RIGHTS prevents newly-created files from granting implicit WRITE_DAC to a split-token owner.
  $own = [Security.Principal.SecurityIdentifier]::new('S-1-3-4')
  $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($own, 'ReadPermissions', $all, 'None', 'Allow'))
  $below = if ($inherit) { $all } else { [Security.AccessControl.InheritanceFlags]'None' }
  foreach ($id in $readers) {
    $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($id, 'ReadAndExecute', $below, 'None', 'Allow'))
  }
  if (Test-Path -LiteralPath $path) {
    $item = Get-Item -LiteralPath $path -Force
    if (-not $item.PSIsContainer -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw ('Not a directory: ' + $path) }
    [IO.Directory]::SetAccessControl($path, $acl)
  } else {
    [IO.Directory]::CreateDirectory($path, $acl) | Out-Null
  }
}
";

/// A batch file: ASCII only, CRLF. The folder is the one the file is in, without its last backslash (a path that
/// ends in one would take the closing quote of an argument with it).
const RUN_CORE_CMD: &str = concat!(
    "@echo off\r\n",
    "setlocal\r\n",
    "set \"DIR=%~dp0\"\r\n",
    "set \"DIR=%DIR:~0,-1%\"\r\n",
    "cd /d \"%DIR%\"\r\n",
    "if exist core.log move /y core.log core.prev.log >nul\r\n",
    "if exist core.stderr.log move /y core.stderr.log core.stderr.prev.log >nul\r\n",
    "\"%DIR%\\pinohub-core.exe\" run -c \"%DIR%\\config.json\" -D \"%DIR%\" 2>\"%DIR%\\core.stderr.log\"\r\n",
    "exit /b %errorlevel%\r\n",
);

/// ASCII only. The core is found by its path, so another `pinohub-core` (the user's own, without a tun device) is
/// left alone.
const STOP_CORE_SCRIPT: &str = r#"$ErrorActionPreference = 'SilentlyContinue'
$dir = Split-Path -Parent $MyInvocation.MyCommand.Path
$exe = Join-Path $dir 'pinohub-core.exe'
Get-Process -Name 'pinohub-core' | Where-Object { $_.Path -eq $exe } | Stop-Process -Force
Stop-ScheduledTask -TaskName 'Pinohub Core'
exit 0
"#;

/// The part of [`DNS_SCRIPT`] which writes `logins.json` from the node's state, both in `$dir`. Only the node and the
/// login of each profile leave the state: it holds the node's key. A state which cannot be read leaves the file as it
/// was, and the suffix is set all the same.
macro_rules! logins_part {
    () => {
        r#"try {
  $state = Get-Content -LiteralPath (Join-Path $dir 'state\tailscaled.state') -Raw | ConvertFrom-Json
  $profiles = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($state._profiles)) | ConvertFrom-Json
  $logins = @($profiles.PSObject.Properties | ForEach-Object { $_.Value } |
    Where-Object { $_.NodeID -and $_.UserProfile.LoginName } |
    ForEach-Object { @{ NodeID = $_.NodeID; LoginName = $_.UserProfile.LoginName } })
  [IO.File]::WriteAllText((Join-Path $dir 'logins.json'), (ConvertTo-Json -InputObject $logins -Compress))
} catch {}
"#
    };
}

/// ASCII only. The first row from the running core is this device.
const DNS_SCRIPT: &str = concat!(
    r#"$ErrorActionPreference = 'Stop'
$dir = Split-Path -Parent $MyInvocation.MyCommand.Path
"#,
    logins_part!(),
    r#"$setup = Get-Content -LiteralPath (Join-Path $dir 'setup.json') -Raw | ConvertFrom-Json
$env:BOX_API_URL = '127.0.0.1:' + $setup.apiPort
$env:BOX_API_SECRET = $setup.secret
$exe = Join-Path $dir 'pinohub-core.exe'
for ($i = 0; $i -lt 10; $i++) {
  # Windows PowerShell 5.1 can turn native stderr into an error even with redirection.
  $rows = @(& { $ErrorActionPreference = 'Continue'; & $exe api tailscale peer list 2>$null })
  $suffix = $null
  if ($LASTEXITCODE -eq 0 -and $rows.Count -gt 0) {
    $columns = $rows[0] -split "\t"
    $ip = $null
    $fqdn = $columns[0].TrimEnd('.')
    if ($columns.Count -ge 3 -and $columns[2] -eq 'yes' -and [Net.IPAddress]::TryParse($columns[1], [ref]$ip) -and $fqdn.Length -le 253 -and $fqdn -match '^[a-z0-9-]+(\.[a-z0-9-]+){2,}$') {
      $suffix = $fqdn.Substring($fqdn.IndexOf('.') + 1)
    }
  }
  $found = Get-DnsClient -InterfaceAlias 'pinohub' -ErrorAction SilentlyContinue
  if ($suffix -and $found) {
    if ($found.ConnectionSpecificSuffix -ne $suffix) { Set-DnsClient -InterfaceAlias 'pinohub' -ConnectionSpecificSuffix $suffix }
    exit 0
  }
  Start-Sleep -Seconds 2
}
exit 1
"#
);

#[derive(Debug, Clone)]
pub struct Layout {
    pub dir: PathBuf,
    pub exe: PathBuf,
    pub setup: PathBuf,
    pub state: PathBuf,
    pub logins: PathBuf,
    pub log: PathBuf,
    pub stderr: PathBuf,
}

impl Layout {
    pub fn new(program_data: &Path) -> Self {
        let dir = program_data.join("Pinohub").join("core");
        Self {
            exe: dir.join("pinohub-core.exe"),
            setup: dir.join("setup.json"),
            state: dir.join("state"),
            logins: dir.join("logins.json"),
            log: dir.join("core.log"),
            stderr: dir.join("core.stderr.log"),
            dir,
        }
    }

    pub fn current() -> Option<Self> {
        std::env::var_os("ProgramData")
            .map(PathBuf::from)
            .map(|p| Self::new(&p))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub fingerprint: String,
    pub proxy_port: u16,
    pub api_port: u16,
    pub secret: String,
}

pub fn installed(layout: &Layout) -> Option<Installed> {
    let text = std::fs::read_to_string(&layout.setup).ok()?;
    serde_json::from_str(&text).ok()
}

/// Unreadable means another user's approval made it: the folder is readable by that user and the administrators only.
pub fn of_another_user(layout: &Layout) -> bool {
    matches!(std::fs::File::open(&layout.setup), Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied)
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

/// Everything the setup depends on: a difference from the installed one asks for the approval again.
pub fn fingerprint(core_hash: &str, o: &Options, node: &str) -> String {
    fingerprint_of(SETUP_VERSION, core_hash, o, node)
}

fn fingerprint_of(version: u32, core_hash: &str, o: &Options, node: &str) -> String {
    let text = format!(
        "{version}\n{core_hash}\n{node}\n{}\n{}",
        o.auth_key, o.control_url
    );
    hex(&Sha256::digest(text.as_bytes()))
}

#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    /// Approving cannot help: the proxy only.
    NotAdministrator,
    /// The proxy only until the user approves.
    Approval,
    Current(Installed),
    /// Only the app's core (or the setup's version) is newer: the elevated core set up before goes on until the user
    /// approves.
    Outdated(Installed),
    /// The elevated core of this very setup ends at once, so approving again would not help: the proxy only.
    Failed,
    /// Only one user of the PC can set it up, and another did: the proxy only.
    OtherUser,
}

pub struct Facts<'a> {
    pub administrator: bool,
    pub installed: Option<Installed>,
    /// The hash of the core in the app's folder.
    pub app_core: &'a str,
    /// The hash of the elevated copy, the one the task runs; `None` when it is not there.
    pub elevated_core: Option<&'a str>,
    pub options: &'a Options,
    pub node: &'a str,
    pub other_user: bool,
    pub ports_taken: bool,
    /// The elevated core ended at once.
    pub failed: bool,
    /// Also when this user may not see the task.
    pub task_missing: bool,
    /// This PC controls another device.
    pub logins_needed: bool,
}

pub fn choose(f: Facts) -> Choice {
    if !f.administrator {
        return Choice::NotAdministrator;
    }
    if f.other_user {
        return Choice::OtherUser;
    }
    let (Some(installed), Some(elevated_core)) = (f.installed, f.elevated_core) else {
        return Choice::Approval;
    };
    // New ports, or the task again: the approval makes both
    if f.ports_taken || (f.failed && f.task_missing) {
        return Choice::Approval;
    }
    let made_by = |version| {
        installed.fingerprint == fingerprint_of(version, elevated_core, f.options, f.node)
    };
    if elevated_core == f.app_core
        && (made_by(SETUP_VERSION) || (!f.logins_needed && made_by(WITHOUT_LOGINS)))
    {
        return if f.failed {
            Choice::Failed
        } else {
            Choice::Current(installed)
        };
    }
    // The old core goes on only if it is the very file the approval put there, set up from these same options
    let usable = (OLDEST_USABLE_SETUP..=SETUP_VERSION).any(made_by);
    if usable && !f.failed {
        Choice::Outdated(installed)
    } else {
        Choice::Approval
    }
}

/// `whoami /groups` lists the local Administrators while not elevated too, as "deny only".
pub fn lists_administrators(groups: &str) -> bool {
    groups.contains("\"S-1-5-32-544\"")
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// `whoami /user /fo csv /nh` gives `"DOMAIN\name","S-1-5-21-…"`.
pub fn parse_whoami(text: &str) -> Option<(String, String)> {
    let line = text.lines().find(|l| l.contains("S-1-"))?;
    let mut parts = line.trim().split("\",\"");
    let name = parts.next()?.trim_start_matches('"').to_owned();
    let sid = parts.next()?.trim_end_matches('"').trim().to_owned();
    (!name.is_empty() && sid.starts_with("S-1-")).then_some((name, sid))
}

pub struct Setup<'a> {
    pub layout: &'a Layout,
    /// `DOMAIN\name` and the SID of the user the approval is for.
    pub user: &'a str,
    pub sid: &'a str,
    pub source: &'a Path,
    /// Its hash, as the setup was made for it: the copy is refused when the file changed since.
    pub source_hash: &'a str,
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
        r"# Global: the ScheduledTasks commands are a module's and do not see the variable of this script block, so a
# task that could not be registered would pass for a setup that worked
$global:ErrorActionPreference = 'Stop'
$log = Join-Path $env:TEMP 'pinohub-setup.log'
Remove-Item -LiteralPath $log -ErrorAction SilentlyContinue
$dir = {dir}
$exe = {exe}
$name = {task}
$stopName = {stop}
$dnsName = {dns}
{protect}# The file of a process that ended is let go a little later: wait until none of the core runs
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
    try {{ [IO.File]::Copy($from, $to, $true); return }}
    catch {{ if ($i -ge 20) {{ throw }}; Start-Sleep -Milliseconds 500 }}
  }}
}}
# Never reuse a pre-existing folder or file that an ordinary process can replace.
$admin = [Security.Principal.SecurityIdentifier]::new('S-1-5-32-544')
$system = [Security.Principal.SecurityIdentifier]::new('S-1-5-18')
$trusted = @($admin.Value, $system.Value)
function Assert-Protected($item) {{
  if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {{ throw ('Reparse point: ' + $item.FullName) }}
  $acl = Get-Acl -LiteralPath $item.FullName
  $ownerLimited = $false
  $read = [int][Security.AccessControl.FileSystemRights]::ReadAndExecute -bor [int][Security.AccessControl.FileSystemRights]::Synchronize
  foreach ($rule in $acl.GetAccessRules($true, $true, [Security.Principal.SecurityIdentifier])) {{
    if ($rule.AccessControlType -ne 'Allow') {{ continue }}
    if ($rule.IdentityReference.Value -notin $trusted -and ([int]$rule.FileSystemRights -band (-bnot $read))) {{ throw ('Unsafe permissions: ' + $item.FullName) }}
    if ($rule.IdentityReference.Value -eq 'S-1-3-4' -and -not ($rule.PropagationFlags -band [Security.AccessControl.PropagationFlags]::InheritOnly)) {{ $ownerLimited = $true }}
  }}
  if (-not $ownerLimited -and $acl.GetOwner([Security.Principal.SecurityIdentifier]).Value -notin $trusted) {{ throw ('Unsafe owner: ' + $item.FullName) }}
}}
function Assert-Tree($path) {{
  $item = Get-Item -LiteralPath $path -Force
  Assert-Protected $item
  if ($item.PSIsContainer) {{ Get-ChildItem -LiteralPath $path -Force | ForEach-Object {{ Assert-Tree $_.FullName }} }}
}}
function New-ProtectedFolder($path, $reader) {{
  if (-not (Test-Path -LiteralPath $path)) {{
    $acl = [Security.AccessControl.DirectorySecurity]::new()
    $acl.SetOwner($admin)
    $acl.SetAccessRuleProtection($true, $false)
    foreach ($id in @($admin, $system)) {{
      $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($id, 'FullControl', 'ContainerInherit,ObjectInherit', 'None', 'Allow'))
    }}
    # OWNER RIGHTS prevents newly-created files from granting implicit WRITE_DAC to a split-token owner.
    $own = [Security.Principal.SecurityIdentifier]::new('S-1-3-4')
    $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($own, 'ReadPermissions', 'ContainerInherit,ObjectInherit', 'None', 'Allow'))
    if ($reader) {{
      $acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($reader, 'ReadAndExecute', 'ContainerInherit,ObjectInherit', 'None', 'Allow'))
    }}
    [IO.Directory]::CreateDirectory($path, $acl) | Out-Null
  }}
  $item = Get-Item -LiteralPath $path -Force
  if (-not $item.PSIsContainer) {{ throw ('Not a directory: ' + $path) }}
  Assert-Protected $item
}}
",
        dir = quote(&layout.dir.to_string_lossy()),
        exe = quote(&layout.exe.to_string_lossy()),
        task = quote(TASK),
        stop = quote(TASK_STOP),
        dns = quote(TASK_DNS),
        protect = PROTECT_FOLDER,
    )
}

pub fn install_script(s: &Setup) -> String {
    let mut out = script_head(s.layout);
    out.push_str(&format!(
        r#"$user = {user}
$sid = {sid}
$source = {source}
$sourceHash = {source_hash}
$oldState = {old}
$dnsScript = {dns_script}
$runScript = {run_script}
$stopScript = {stop_script}
$parent = Split-Path -Parent $dir
$metadata = Join-Path $dir 'setup.json'
$configFile = Join-Path $dir 'config.json'
$newExe = Join-Path $dir 'pinohub-core.new.exe'
$oldExe = Join-Path $dir 'pinohub-core.old.exe'
$oldMetadata = $null
$code = 0
try {{
  $expected = Join-Path ([Environment]::GetFolderPath('CommonApplicationData')) 'Pinohub\core'
  if ($dir -ne $expected) {{ throw 'Unexpected setup directory' }}
  $reader = [Security.Principal.SecurityIdentifier]::new($sid)
  # The extra monitor's approval puts its folder here too: every user may look into this one, not write
  Set-ProtectedFolder $parent @([Security.Principal.SecurityIdentifier]::new('S-1-5-32-545')) $false
  New-ProtectedFolder $dir $reader
  Assert-Tree $dir
  # The new core is copied beside the old one and checked before anything is touched
  Copy-Retry $source $newExe
  if ((Get-FileHash -LiteralPath $newExe -Algorithm SHA256).Hash -ne $sourceHash) {{ throw 'The core changed while the administrator rights were asked' }}
  # What runs now is kept, to go back to when the rest fails
  if ((Test-Path -LiteralPath $metadata) -and (Test-Path -LiteralPath $exe) -and (Test-Path -LiteralPath $configFile)) {{
    $oldConfig = [IO.File]::ReadAllBytes($configFile)
    Copy-Retry $exe $oldExe
    $oldMetadata = [IO.File]::ReadAllBytes($metadata)
  }}
  # The metadata goes first: Pinohub does not start the old core again while it is replaced
  if (Test-Path -LiteralPath $metadata) {{ Remove-Item -LiteralPath $metadata -Force }}
  Stop-Core
  Stop-ScheduledTask -TaskName $dnsName -ErrorAction SilentlyContinue
  Copy-Retry $newExe $exe
  $state = Join-Path $dir 'state'
  $importState = -not (Test-Path -LiteralPath $state)
  New-ProtectedFolder $state $null
  if ($importState -and (Test-Path -LiteralPath $oldState)) {{
    # Import only the node's state file, not a user-owned directory tree.
    $oldFile = Join-Path $oldState 'tailscaled.state'
    if (Test-Path -LiteralPath $oldFile -PathType Leaf) {{ Copy-Item -LiteralPath $oldFile -Destination $state -Force }}
  }}
  [IO.File]::WriteAllBytes($configFile, [Convert]::FromBase64String({config}))
  [IO.File]::WriteAllBytes((Join-Path $dir 'dns.ps1'), [Convert]::FromBase64String($dnsScript))
  # The task runs this file, not the core: it keeps the core's stderr (a task drops it)
  $runCmd = Join-Path $dir 'run-core.cmd'
  [IO.File]::WriteAllBytes($runCmd, [Convert]::FromBase64String($runScript))
  # /d: the user's AutoRun command is not run with the task's privilege
  $system32 = [Environment]::SystemDirectory
  $action = New-ScheduledTaskAction -Execute (Join-Path $system32 'cmd.exe') -Argument ('/d /e:on /v:off /s /c ""' + $runCmd + '""') -WorkingDirectory $dir
  $principal = New-ScheduledTaskPrincipal -UserId $user -LogonType S4U -RunLevel Highest
  $settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew
  Register-ScheduledTask -TaskName $name -Action $action -Principal $principal -Settings $settings -Force | Out-Null
  # What ends the core: the user may only start it (the task's own list: administrators and the system change it)
  [IO.File]::WriteAllBytes((Join-Path $dir 'stop-core.ps1'), [Convert]::FromBase64String($stopScript))
  $powershell = Join-Path $system32 'WindowsPowerShell\v1.0\powershell.exe'
  $stopAction = New-ScheduledTaskAction -Execute $powershell -Argument ('-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "' + (Join-Path $dir 'stop-core.ps1') + '"')
  $stopPrincipal = New-ScheduledTaskPrincipal -UserId 'SYSTEM' -LogonType ServiceAccount -RunLevel Highest
  Register-ScheduledTask -TaskName $stopName -Action $stopAction -Principal $stopPrincipal -Settings $settings -Force | Out-Null
  # What sets the tun device's DNS suffix: the system runs the script of the folder the user cannot write
  $dnsAction = New-ScheduledTaskAction -Execute $powershell -Argument ('-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "' + (Join-Path $dir 'dns.ps1') + '"')
  Register-ScheduledTask -TaskName $dnsName -Action $dnsAction -Principal $stopPrincipal -Settings $settings -Force | Out-Null
  $service = New-Object -ComObject 'Schedule.Service'
  $service.Connect()
  foreach ($n in @($name, $stopName, $dnsName)) {{
    # Do not let the task service add an ACE for the principal (TASK_DONT_ADD_PRINCIPAL_ACE).
    $service.GetFolder('\').GetTask($n).SetSecurityDescriptor("O:BAD:P(A;;FA;;;BA)(A;;FA;;;SY)(A;;FRFX;;;$sid)", 16)
  }}
  [IO.File]::WriteAllBytes($metadata, [Convert]::FromBase64String({setup}))
}} catch {{
  $code = 1
  ($_ | Out-String) | Set-Content -LiteralPath $log -Encoding UTF8
  if ($oldMetadata) {{
    try {{
      Stop-Core
      Copy-Retry $oldExe $exe
      [IO.File]::WriteAllBytes($configFile, $oldConfig)
      [IO.File]::WriteAllBytes($metadata, $oldMetadata)
    }} catch {{ ($_ | Out-String) | Add-Content -LiteralPath $log -Encoding UTF8 }}
  }}
}}
Remove-Item -LiteralPath $newExe, $oldExe -Force -ErrorAction SilentlyContinue
exit $code
"#,
        user = quote(s.user),
        sid = quote(s.sid),
        source = quote(&s.source.to_string_lossy()),
        source_hash = quote(s.source_hash),
        old = quote(&s.old_state.to_string_lossy()),
        dns_script = quote(&b64(DNS_SCRIPT.as_bytes())),
        run_script = quote(&b64(RUN_CORE_CMD.as_bytes())),
        stop_script = quote(&b64(STOP_CORE_SCRIPT.as_bytes())),
        config = quote(&b64(s.config_json.as_bytes())),
        setup = quote(&b64(s.setup_json.as_bytes())),
    ));
    out
}

/// Not disabled: the OS's Tailscale starts again at the next boot.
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

/// `powershell -EncodedCommand` reads base64 of UTF-16.
pub fn encode_command(script: &str) -> String {
    let bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    b64(&bytes)
}

/// The script returned runs `inner` elevated and exits with its exit code, or with 2 when the user said no to UAC.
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
    format!(
        "$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'; Start-ScheduledTask -TaskName {}",
        quote(TASK)
    )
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
    use tauri_kit::session_end;

    pub fn powershell(script: &str) -> std::io::Result<Output> {
        session_end::output(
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
                .stdin(std::process::Stdio::null()),
        )
    }

    /// Only for one line without double quotes: it goes as it is to `-Command`.
    pub fn powershell_line(script: &str) -> std::io::Result<Output> {
        session_end::output(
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
                .stdin(std::process::Stdio::null()),
        )
    }

    pub fn whoami() -> std::io::Result<Output> {
        session_end::output(
            std::process::Command::new("whoami.exe")
                .args(["/user", "/fo", "csv", "/nh"])
                .creation_flags(0x0800_0000),
        )
    }

    pub fn groups() -> std::io::Result<Output> {
        session_end::output(
            std::process::Command::new("whoami.exe")
                .args(["/groups", "/fo", "csv", "/nh"])
                .creation_flags(0x0800_0000),
        )
    }
}

/// The error is what to tell the user.
#[cfg(windows)]
pub fn run_elevated(inner: &str) -> Result<(), String> {
    let out = run::powershell_line(&launcher(inner))
        .map_err(|e| format!("PowerShell を起動できません（{e}）"))?;
    match out.status.code() {
        Some(0) => Ok(()),
        Some(2) => Err(DECLINED.into()),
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

/// The tasks run with the user's own highest privilege, so another administrator's password does not help. The user
/// is taken as one when it cannot be told.
#[cfg(windows)]
pub fn administrator() -> bool {
    static IS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *IS.get_or_init(|| match run::groups() {
        Ok(out) if out.status.success() => {
            lists_administrators(&String::from_utf8_lossy(&out.stdout))
        }
        _ => true,
    })
}

/// `sc query` needs no privilege.
#[cfg(windows)]
pub fn service_running(name: &str) -> bool {
    let mut cmd = std::process::Command::new("sc.exe");
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.args(["query", name]);
    tauri_kit::session_end::output(&mut cmd)
        .map(|o| String::from_utf8_lossy(&o.stdout).contains("RUNNING"))
        .unwrap_or(false)
}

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

/// Runs the DNS task, which also writes `logins.json`.
#[cfg(windows)]
pub fn set_dns_suffix() {
    let _ = run::powershell(&dns_script());
}

/// Stops the task before a different session can use the same routes and DNS.
#[cfg(windows)]
pub fn stop() {
    // One script, the state included: each PowerShell takes seconds to start, and an update waits only so long
    let script = format!(
        "if ((Get-ScheduledTask -TaskName {task} -ErrorAction SilentlyContinue).State -ne 'Running') {{ exit 0 }}; {stop}; for ($i = 0; $i -lt 25; $i++) {{ if ((Get-ScheduledTask -TaskName {task}).State -ne 'Running') {{ exit 0 }}; Start-Sleep -Milliseconds 200 }}; exit 1",
        task = quote(TASK),
        stop = stop_script(),
    );
    // No PowerShell can be run while the Windows session ends: nothing to say then
    if run::powershell(&script).is_ok_and(|out| !out.status.success()) {
        crate::diag::warn("tunnel", "the elevated tailnet task did not stop");
    }
}

/// `Running`, `Ready`, `Missing`, ...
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

    fn script_for_a_user(l: &Layout) -> String {
        install_script(&Setup {
            layout: l,
            user: r"PC\u",
            sid: "S-1-5-21-1-2-3-1001",
            source: Path::new(r"C:\a\pinohub-core.exe"),
            source_hash: "ab",
            old_state: Path::new(r"C:\a\tailscale"),
            config_json: "{}",
            setup_json: "{}",
        })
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
        let idle = Options {
            enabled: false,
            ..Options::default()
        };
        assert_eq!(base, fingerprint("aa", &idle, "n"));
    }

    /// The states in development/tunnel.md, "PC". The OS's Tailscale is looked at before `choose`.
    #[test]
    fn what_runs_for_each_state_of_a_windows_pc() {
        let o = Options::default();
        let renamed = Options {
            auth_key: "tskey-new".into(),
            ..Options::default()
        };
        let setup = |version: u32| Installed {
            fingerprint: fingerprint_of(version, "old", &o, "n"),
            proxy_port: 1,
            api_port: 2,
            secret: "s".into(),
        };
        let was = setup(SETUP_VERSION);
        let facts = |installed: Option<Installed>, app_core: &'static str| Facts {
            administrator: true,
            elevated_core: installed.as_ref().map(|_| "old"),
            installed,
            app_core,
            options: &o,
            node: "n",
            other_user: false,
            ports_taken: false,
            failed: false,
            task_missing: false,
            logins_needed: true,
        };
        assert_eq!(choose(facts(None, "old")), Choice::Approval);
        assert_eq!(
            choose(facts(Some(was.clone()), "old")),
            Choice::Current(was.clone())
        );
        assert_eq!(
            choose(facts(Some(was.clone()), "new")),
            Choice::Outdated(was.clone())
        );
        let before = setup(WITHOUT_LOGINS);
        assert_eq!(
            choose(facts(Some(before.clone()), "old")),
            Choice::Outdated(before.clone())
        );
        // Nothing is asked of a PC which controls no other device
        let alone = |installed, app_core| Facts {
            logins_needed: false,
            ..facts(Some(installed), app_core)
        };
        assert_eq!(
            choose(alone(before.clone(), "old")),
            Choice::Current(before.clone())
        );
        assert_eq!(
            choose(alone(before.clone(), "new")),
            Choice::Outdated(before)
        );
        let older = setup(OLDEST_USABLE_SETUP - 1);
        assert_eq!(choose(facts(Some(older), "new")), Choice::Approval);
        let swapped = Facts {
            elevated_core: Some("other"),
            ..facts(Some(was.clone()), "new")
        };
        assert_eq!(choose(swapped), Choice::Approval);
        let swapped_current = Facts {
            elevated_core: Some("other"),
            ..facts(Some(was.clone()), "old")
        };
        assert_eq!(choose(swapped_current), Choice::Approval);
        let changed = Facts {
            options: &renamed,
            ..facts(Some(was.clone()), "new")
        };
        assert_eq!(choose(changed), Choice::Approval);
        let gone = Facts {
            elevated_core: None,
            ..facts(Some(was.clone()), "old")
        };
        assert_eq!(choose(gone), Choice::Approval);
        let taken = Facts {
            ports_taken: true,
            ..facts(Some(was.clone()), "old")
        };
        assert_eq!(choose(taken), Choice::Approval);
        let other = Facts {
            other_user: true,
            ..facts(None, "old")
        };
        assert_eq!(choose(other), Choice::OtherUser);
        for app_core in ["old", "new"] {
            let gone = Facts {
                failed: true,
                task_missing: true,
                ..facts(Some(was.clone()), app_core)
            };
            assert_eq!(choose(gone), Choice::Approval);
        }
        for installed in [None, Some(was.clone())] {
            let user = Facts {
                administrator: false,
                ..facts(installed, "new")
            };
            assert_eq!(choose(user), Choice::NotAdministrator);
        }
        let old_fails = Facts {
            failed: true,
            ..facts(Some(was.clone()), "new")
        };
        assert_eq!(choose(old_fails), Choice::Approval);
        let new_fails = Facts {
            failed: true,
            ..facts(Some(was), "old")
        };
        assert_eq!(choose(new_fails), Choice::Failed);
    }

    /// An elevated core stays on a PC until its user approves again, so each new core needs the decision whether the
    /// one set up before may still run.
    #[test]
    fn a_new_core_comes_with_a_decision_on_the_old_ones() {
        let release = include_str!("../../../../core/core.release");
        let tag = release.lines().find_map(|l| l.strip_prefix("TAG="));
        // When this fails after a new core: if the old one must not run any more (a security fix, an API or config
        // this app cannot use), raise SETUP_VERSION and set OLDEST_USABLE_SETUP to it. Then write the new values here.
        assert_eq!(
            (tag, SETUP_VERSION, OLDEST_USABLE_SETUP),
            (Some("core-3"), 7, 5)
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_setup_this_user_may_not_read_is_another_users() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("pinohub-other-test-{}", std::process::id()));
        let l = Layout::new(&dir);
        assert!(!of_another_user(&l));
        std::fs::create_dir_all(&l.dir).unwrap();
        std::fs::write(&l.setup, "{}").unwrap();
        assert!(!of_another_user(&l));
        std::fs::set_permissions(&l.setup, std::fs::Permissions::from_mode(0o000)).unwrap();
        assert!(of_another_user(&l));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_administrators_group_is_found_by_its_sid() {
        let admin = r#""BUILTIN\Administrators","Alias","S-1-5-32-544","Group used for deny only""#;
        let user = r#""BUILTIN\Users","Alias","S-1-5-32-545","Mandatory group""#;
        assert!(lists_administrators(admin));
        assert!(!lists_administrators(user));
    }

    #[test]
    fn the_uninstaller_removes_what_the_approval_set_up() {
        let hooks = include_str!("../../windows/hooks.nsh");
        assert!(hooks.contains("foreach ($$s in @('',' Stop',' Dns'))"));
        assert!(hooks.contains("$$n='Pinohub Core'+$$s"));
        assert_eq!(
            [TASK, TASK_STOP, TASK_DNS],
            ["Pinohub Core", "Pinohub Core Stop", "Pinohub Core Dns"]
        );
        assert!(hooks.contains("Unregister-ScheduledTask"));
        assert!(hooks.contains("[IO.Directory]::Delete($$d,$$true)"));
        assert!(hooks.contains("${If} $UpdateMode <> 1"));
    }

    #[test]
    fn the_install_script_carries_what_it_needs_and_locks_the_folders() {
        let l = layout();
        let script = install_script(&Setup {
            layout: &l,
            user: r"PC\o'neil",
            sid: "S-1-5-21-1-2-3-1001",
            source: Path::new(r"C:\Program Files\Pinohub\pinohub-core.exe"),
            source_hash: "ab",
            old_state: Path::new(r"C:\Users\o'neil\AppData\Roaming\pinohub\tunnel\tailscale"),
            config_json: r#"{"a":1}"#,
            setup_json: r#"{"b":2}"#,
        });
        assert!(script.contains(r"'PC\o''neil'"));
        assert!(script.contains("S-1-5-21-1-2-3-1001"));
        assert!(script.contains("'ReadAndExecute'"));
        assert!(script.contains("New-ProtectedFolder $state $null"));
        assert!(script.contains("[IO.FileAttributes]::ReparsePoint"));
        assert!(script.contains("S-1-3-4"));
        assert!(script.contains("Set-ProtectedFolder $parent @("));
        assert!(script.contains("[IO.Directory]::SetAccessControl($path, $acl)"));
        assert!(
            script.find("Set-ProtectedFolder $parent").unwrap()
                < script.find("New-ProtectedFolder $dir").unwrap()
        );
        assert!(script.contains("$sourceHash = 'ab'"));
        assert!(script.contains("$global:ErrorActionPreference = 'Stop'"));
        let order = [
            "Assert-Tree $dir",
            "Copy-Retry $source $newExe",
            "Get-FileHash -LiteralPath $newExe",
            "Copy-Retry $exe $oldExe",
            "Remove-Item -LiteralPath $metadata",
            "Copy-Retry $newExe $exe",
            "$code = 1",
            "Copy-Retry $oldExe $exe",
            "WriteAllBytes($metadata, $oldMetadata)",
        ];
        let places: Vec<_> = order
            .iter()
            .map(|part| script.rfind(part).unwrap_or_else(|| panic!("{part}")))
            .collect();
        assert!(places.windows(2).all(|w| w[0] < w[1]), "{places:?}");
        // The old setup is no longer offered to Pinohub while its core is replaced
        assert!(
            script.find("Remove-Item -LiteralPath $metadata").unwrap()
                < script.find("\n  Stop-Core\n").unwrap()
        );
        assert!(
            script.find(".SetSecurityDescriptor(").unwrap()
                < script.find("WriteAllBytes($metadata").unwrap()
        );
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
        let script = script_for_a_user(&layout());
        assert!(script.contains(&b64(DNS_SCRIPT.as_bytes())));
        assert!(script.contains("Register-ScheduledTask -TaskName $dnsName"));
        assert!(script.contains("@($name, $stopName, $dnsName)"));
        assert!(dns_script().contains("Pinohub Core Dns"));
        // The task runs with the privilege: nothing may come in from outside
        assert!(DNS_SCRIPT.is_ascii());
        assert!(DNS_SCRIPT.contains("peer list"));
        assert!(DNS_SCRIPT.contains("Set-DnsClient -InterfaceAlias 'pinohub'"));
        assert!(!DNS_SCRIPT.contains("$args"));
    }

    /// What the DNS task writes for mouse and keyboard sharing, by the same PowerShell on a made state.
    #[cfg(windows)]
    #[test]
    fn the_logins_are_written_without_the_rest_of_the_state() {
        let dir = std::env::temp_dir().join(format!("pinohub-logins-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("state")).unwrap();
        let profiles = r#"{"a":{"NodeID":"nME","Key":"profile-key","UserProfile":{"LoginName":"alice@github"}},
            "b":{"NodeID":"","Key":"other-key","UserProfile":{"LoginName":"bob@github"}}}"#;
        let state = serde_json::json!({
            "_machinekey": b64(b"machine-key"),
            "_profiles": b64(profiles.as_bytes()),
        });
        std::fs::write(
            dir.join("state").join("tailscaled.state"),
            state.to_string(),
        )
        .unwrap();
        let script = format!(
            "$dir = {}\n{}",
            quote(&dir.to_string_lossy()),
            logins_part!()
        );
        assert!(run::powershell(&script).unwrap().status.success());
        let written = std::fs::read_to_string(dir.join("logins.json")).unwrap();
        let rows: serde_json::Value = serde_json::from_str(&written).unwrap();
        assert_eq!(
            rows,
            serde_json::json!([{ "NodeID": "nME", "LoginName": "alice@github" }])
        );
        assert!(!written.contains("key"), "{written}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_core_task_runs_a_file_that_keeps_stderr() {
        let l = layout();
        let script = script_for_a_user(&l);
        assert!(script.contains("Join-Path $system32 'cmd.exe'"));
        assert!(script.contains("'/d /e:on /v:off /s /c \"\"' + $runCmd + '\"\"'"));
        assert!(!script.contains("$env:SystemRoot"));
        assert!(script.contains(&b64(RUN_CORE_CMD.as_bytes())));
        assert!(!script.contains("-Execute $runCmd"));
        assert!(
            script.find("WriteAllBytes($runCmd").unwrap()
                < script
                    .find("Register-ScheduledTask -TaskName $name")
                    .unwrap()
        );
        assert!(!script.contains("-Execute $exe"));
        assert!(RUN_CORE_CMD.is_ascii());
        assert!(RUN_CORE_CMD.lines().all(|line| !line.is_empty()));
        assert!(RUN_CORE_CMD.contains("\r\n") && !RUN_CORE_CMD.replace("\r\n", "").contains('\n'));
        assert!(RUN_CORE_CMD.contains(r#""%DIR%\pinohub-core.exe" run -c "%DIR%\config.json" -D "%DIR%" 2>"%DIR%\core.stderr.log""#));
        assert_eq!(l.stderr.file_name().unwrap(), "core.stderr.log");
        assert_eq!(l.log.file_name().unwrap(), "core.log");
        assert!(RUN_CORE_CMD.find("core.prev.log").unwrap() < RUN_CORE_CMD.find("run -c").unwrap());
        assert!(
            RUN_CORE_CMD.find("core.stderr.prev.log").unwrap()
                < RUN_CORE_CMD.find("run -c").unwrap()
        );
        assert!(RUN_CORE_CMD.trim_end().ends_with("exit /b %errorlevel%"));
    }

    #[test]
    fn the_stop_task_ends_the_core_and_not_only_the_batch_file() {
        let script = script_for_a_user(&layout());
        // `schtasks /End` would end run-core.cmd only and leave the core it started
        assert!(script.contains(&b64(STOP_CORE_SCRIPT.as_bytes())));
        assert!(script.contains("'stop-core.ps1'"));
        assert!(!script.contains("schtasks.exe"));
        assert!(
            script
                .find("WriteAllBytes((Join-Path $dir 'stop-core.ps1')")
                .unwrap()
                < script
                    .find("Register-ScheduledTask -TaskName $stopName")
                    .unwrap()
        );
        assert!(STOP_CORE_SCRIPT.is_ascii());
        assert!(STOP_CORE_SCRIPT.contains("$_.Path -eq $exe"));
        assert!(STOP_CORE_SCRIPT.contains(&format!("Stop-ScheduledTask -TaskName '{TASK}'")));
        assert!(
            STOP_CORE_SCRIPT.find("Stop-Process").unwrap()
                < STOP_CORE_SCRIPT.find("Stop-ScheduledTask").unwrap()
        );
        assert!(!STOP_CORE_SCRIPT.contains("$args"));
    }

    #[test]
    fn the_scripts_wait_for_the_core_to_let_go_of_its_file() {
        let script = script_for_a_user(&layout());
        // Not a bare Copy-Item: the copy is tried again while the file is still held
        assert!(script.contains("Copy-Retry $newExe $exe"));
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
        assert!(!outer.contains('"') && !outer.contains('\n'));
        let enc = encode_command("a");
        assert_eq!(enc, "YQA=");
    }

    #[cfg(windows)]
    #[test]
    fn windows_powershell_parses_the_task_and_setup_scripts() {
        let l = layout();
        let setup = install_script(&Setup {
            layout: &l,
            user: r"PC\user",
            sid: "S-1-5-21-1-2-3-1001",
            source: Path::new(r"C:\O'Brien\pinohub-core.exe"),
            source_hash: "ab",
            old_state: Path::new(r"C:\O'Brien\tailscale"),
            config_json: "{}",
            setup_json: "{}",
        });
        let monitor = crate::display::vdd::install_script(Path::new(r"C:\O'Brien\display"));
        for script in [setup.as_str(), &monitor, DNS_SCRIPT, STOP_CORE_SCRIPT] {
            // From a file: the script is too long to be an argument of the parser's own command line
            let file =
                std::env::temp_dir().join(format!("pinohub-parse-{}.ps1", std::process::id()));
            std::fs::write(&file, script).unwrap();
            let script = format!(
                "$tokens = $null; $errors = $null; [void][System.Management.Automation.Language.Parser]::ParseFile({}, [ref]$tokens, [ref]$errors); if ($errors) {{ $errors | Out-String | Write-Output; exit 1 }}",
                quote(&file.to_string_lossy())
            );
            let output = run::powershell(&script).unwrap();
            assert!(
                output.status.success(),
                "{} {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    #[test]
    fn the_scripts_are_short_enough_for_a_command_line() {
        let l = layout();
        // The real config is about 2 KB; exercise the overhead with a much larger config.
        let big = "x".repeat(5_000);
        let inner = install_script(&Setup {
            layout: &l,
            user: r"DOMAIN\someone",
            sid: "S-1-5-21-1111111111-2222222222-3333333333-1001",
            source: Path::new(r"C:\Users\someone\AppData\Local\Pinohub\pinohub-core.exe"),
            source_hash: &"a".repeat(64),
            old_state: Path::new(r"C:\Users\someone\AppData\Roaming\pinohub\tunnel\tailscale"),
            config_json: &big,
            setup_json: "{}",
        });
        // CreateProcess takes 32767 characters
        assert!(launcher(&inner).len() < 30_000);
    }
}
