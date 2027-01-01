# Verifies NSIS_HOOK_PREINSTALL and PINOHUB_REMOVE_OLD_CLI on Windows:
# 1. Unlocked 3pino-works.exe stays intact and stale .old files are removed.
# 2. Running 3pino-works.exe stays intact after PREINSTALL (cancel keeps CLI) without reboot flag.
# 3. Overwriting 3pino-works.exe succeeds while the old process is still running.
# 4. A second update while .old is locked uses the fallback rename and still restores 3pino-works.exe.
# 5. Once processes exit, stale .old files are cleaned up on the next run.
# 6. pinohub.exe (the old name) and its .old files are deleted.
# 7. A running pinohub.exe is moved aside without an error, and deleted by a later run.
# 8. The app is ended before its core, and every core run from the install folder is ended and can be overwritten.
#    A core run from another folder goes on.
$ErrorActionPreference = 'Stop'

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$harness = Join-Path $scriptDir 'cli-preinstall-harness.exe'
if (-not (Test-Path -LiteralPath $harness -PathType Leaf)) {
  throw "missing $harness"
}

$csc = Join-Path $env:SystemRoot 'Microsoft.NET\Framework64\v4.0.30319\csc.exe'
if (-not (Test-Path -LiteralPath $csc -PathType Leaf)) {
  throw "missing $csc"
}

# A space and an apostrophe, as a user's folder may have them
$base = Join-Path ([System.IO.Path]::GetTempPath()) ("pinohub preinstall o'neil " + [Guid]::NewGuid().ToString('N'))
$dir = $base.TrimEnd('\')
New-Item -ItemType Directory -Path $dir | Out-Null

$procs = @()

function Invoke-Harness {
  $resultsFile = Join-Path $dir 'preinstall-results.txt'
  if (Test-Path -LiteralPath $resultsFile) {
    Remove-Item -LiteralPath $resultsFile -Force
  }
  $proc = Start-Process -FilePath $harness -ArgumentList "/D=$dir" -Wait -PassThru
  if ($proc.ExitCode -ne 0) {
    throw "harness exited with $($proc.ExitCode)"
  }
  if (-not (Test-Path -LiteralPath $resultsFile -PathType Leaf)) {
    throw 'harness did not write preinstall-results.txt'
  }
  $lines = Get-Content -LiteralPath $resultsFile
  if ($lines -notcontains 'errors|0') {
    throw "unexpected errors flag: $($lines -join ', ')"
  }
  if ($lines -notcontains 'reboot|0') {
    throw "unexpected reboot flag: $($lines -join ', ')"
  }
}

function Assert-Hash($path, $expected, $label) {
  if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
    throw "${label}: missing $path"
  }
  $actual = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
  if ($actual -ne $expected) {
    throw "${label}: hash mismatch for $path (expected $expected, got $actual)"
  }
}

try {
  # Build a minimal standalone PE executable that sleeps without keeping an extra file handle
  # open on itself (unlike an NSIS stub).
  $sleeperSrc = Join-Path $dir 'sleeper.cs'
  $sleeper = Join-Path $dir 'sleeper.exe'
  [System.IO.File]::WriteAllText($sleeperSrc, 'class Sleeper { static void Main() { System.Threading.Thread.Sleep(60000); } }')
  & $csc /nologo /target:exe /out:$sleeper $sleeperSrc
  if ($LASTEXITCODE -ne 0) {
    throw "csc failed (exit $LASTEXITCODE)"
  }

  $cliPath = Join-Path $dir '3pino-works.exe'
  $oldPath = Join-Path $dir '3pino-works.exe.old'
  $sleeperHash = (Get-FileHash -LiteralPath $sleeper -Algorithm SHA256).Hash

  # 1. Unlocked 3pino-works.exe + stale .old files
  [System.IO.File]::WriteAllBytes($cliPath, [System.Text.Encoding]::ASCII.GetBytes('cli-v1'))
  $v1Hash = (Get-FileHash -LiteralPath $cliPath -Algorithm SHA256).Hash
  [System.IO.File]::WriteAllBytes($oldPath, [System.Text.Encoding]::ASCII.GetBytes('stale-old'))
  [System.IO.File]::WriteAllBytes((Join-Path $dir '3pino-works.exe.old.999.1'), [System.Text.Encoding]::ASCII.GetBytes('stale-old-fallback'))
  Invoke-Harness
  Assert-Hash $cliPath $v1Hash 'case1-unlocked'
  $leftovers = @(Get-ChildItem -LiteralPath $dir -Filter '3pino-works.exe.old*')
  if ($leftovers.Count -ne 0) {
    throw "case1-unlocked: stale .old remained: $($leftovers.Name -join ', ')"
  }
  Write-Host 'case 1 (unlocked + stale cleanup): passed'

  # 2. Running 3pino-works.exe (cancel scenario)
  Copy-Item -LiteralPath $sleeper -Destination $cliPath -Force
  $p1 = Start-Process -FilePath $cliPath -WindowStyle Hidden -PassThru
  $procs += $p1
  Start-Sleep -Milliseconds 300
  if ($p1.HasExited) { throw 'case2-running: sleeper 1 exited early' }
  Invoke-Harness
  if ($p1.HasExited) { throw 'case2-running: sleeper 1 stopped unexpectedly' }
  Assert-Hash $cliPath $sleeperHash 'case2-running-cancel-keeps-cli'
  if (-not (Test-Path -LiteralPath $oldPath -PathType Leaf)) {
    throw 'case2-running: expected 3pino-works.exe.old to hold the running image'
  }
  Write-Host 'case 2 (running cancel keeps 3pino-works.exe, no reboot flag): passed'

  # 3. Overwrite while old process is still running (update scenario)
  $v2Bytes = [System.Text.Encoding]::ASCII.GetBytes('cli-v2-replacement')
  [System.IO.File]::WriteAllBytes($cliPath, $v2Bytes)
  $v2Hash = (Get-FileHash -LiteralPath $cliPath -Algorithm SHA256).Hash
  if ($p1.HasExited) { throw 'case3-overwrite: sleeper 1 stopped unexpectedly' }
  Assert-Hash $cliPath $v2Hash 'case3-overwrite'
  Write-Host 'case 3 (overwrite while running): passed'

  # 4. Second running update while 3pino-works.exe.old is still locked (fallback rename)
  Copy-Item -LiteralPath $sleeper -Destination $cliPath -Force
  $p2 = Start-Process -FilePath $cliPath -WindowStyle Hidden -PassThru
  $procs += $p2
  Start-Sleep -Milliseconds 300
  if ($p2.HasExited) { throw 'case4-fallback: sleeper 2 exited early' }
  Invoke-Harness
  if ($p1.HasExited -or $p2.HasExited) { throw 'case4-fallback: sleeper stopped unexpectedly' }
  Assert-Hash $cliPath $sleeperHash 'case4-fallback-keeps-cli'
  $fallbacks = @(Get-ChildItem -LiteralPath $dir -Filter '3pino-works.exe.old.*')
  if ($fallbacks.Count -eq 0) {
    throw 'case4-fallback: expected fallback 3pino-works.exe.old.<tick>.<hwnd>'
  }
  [System.IO.File]::WriteAllBytes($cliPath, $v2Bytes)
  Assert-Hash $cliPath $v2Hash 'case4-fallback-overwrite'
  Write-Host 'case 4 (fallback rename while .old locked): passed'

  # 5. Cleanup after all running CLI processes exit
  foreach ($p in $procs) {
    if (-not $p.HasExited) {
      Stop-Process -Id $p.Id -Force
      $null = $p.WaitForExit(5000)
    }
  }
  $procs = @()
  Start-Sleep -Milliseconds 300
  Invoke-Harness
  Assert-Hash $cliPath $v2Hash 'case5-cleanup'
  $leftovers = @(Get-ChildItem -LiteralPath $dir -Filter '3pino-works.exe.old*')
  if ($leftovers.Count -ne 0) {
    throw "case5-cleanup: stale .old remained: $($leftovers.Name -join ', ')"
  }
  Write-Host 'case 5 (cleanup after exit): passed'

  # 6. The old name, not running
  $legacy = Join-Path $dir 'pinohub.exe'
  foreach ($name in @('pinohub.exe', 'pinohub.exe.old', 'pinohub.exe.old.999.1')) {
    [System.IO.File]::WriteAllBytes((Join-Path $dir $name), [System.Text.Encoding]::ASCII.GetBytes('legacy'))
  }
  Invoke-Harness
  $leftovers = @(Get-ChildItem -LiteralPath $dir -Filter 'pinohub.exe*')
  if ($leftovers.Count -ne 0) {
    throw "case6-legacy: remained: $($leftovers.Name -join ', ')"
  }
  Assert-Hash $cliPath $v2Hash 'case6-legacy-keeps-cli'
  Write-Host 'case 6 (old name deleted): passed'

  # 7. The old name, running
  Copy-Item -LiteralPath $sleeper -Destination $legacy
  $p3 = Start-Process -FilePath $legacy -WindowStyle Hidden -PassThru
  $procs += $p3
  Start-Sleep -Milliseconds 300
  if ($p3.HasExited) { throw 'case7-legacy-running: sleeper exited early' }
  Invoke-Harness
  if ($p3.HasExited) { throw 'case7-legacy-running: sleeper stopped unexpectedly' }
  if (Test-Path -LiteralPath $legacy) { throw 'case7-legacy-running: pinohub.exe remained' }
  Stop-Process -Id $p3.Id -Force
  $null = $p3.WaitForExit(5000)
  Start-Sleep -Milliseconds 300
  Invoke-Harness
  $leftovers = @(Get-ChildItem -LiteralPath $dir -Filter 'pinohub.exe*')
  if ($leftovers.Count -ne 0) {
    throw "case7-legacy-running: remained: $($leftovers.Name -join ', ')"
  }
  Write-Host 'case 7 (running old name moved aside, then deleted): passed'

  # 8. The core, started as the app starts it: with no window
  function Start-NoWindow($path) {
    $info = [System.Diagnostics.ProcessStartInfo]::new($path)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    [System.Diagnostics.Process]::Start($info)
  }
  $core = Join-Path $dir 'pinohub-core.exe'
  $otherDir = Join-Path $dir 'elsewhere'
  New-Item -ItemType Directory -Path $otherDir | Out-Null
  $otherCore = Join-Path $otherDir 'pinohub-core.exe'
  Copy-Item -LiteralPath $sleeper -Destination $core
  Copy-Item -LiteralPath $sleeper -Destination $otherCore
  $run = Start-NoWindow $core
  $api = Start-NoWindow $core
  $other = Start-NoWindow $otherCore
  $procs += $run, $api, $other
  Start-Sleep -Milliseconds 300
  if ($run.HasExited -or $api.HasExited -or $other.HasExited) { throw 'case8-core: a sleeper exited early' }
  $took = Measure-Command { Invoke-Harness }
  Write-Host "case 8: the preinstall hook took $([int]$took.TotalSeconds) s"
  if (-not $run.HasExited -or -not $api.HasExited) { throw 'case8-core: a core of the install folder still runs' }
  if ($other.HasExited) { throw 'case8-core: a core of another folder was ended' }
  $asked = Get-Content -LiteralPath (Join-Path $dir 'app-check.txt') -Raw
  if ($asked -ne "$(Join-Path $dir 'pinohub-app.exe')|core-running") { throw "case8-core: the app was not ended first: $asked" }
  Assert-Hash $core $sleeperHash 'case8-core-kept'
  [System.IO.File]::WriteAllBytes($core, $v2Bytes)
  Assert-Hash $core $v2Hash 'case8-core-overwrite'
  Write-Host 'case 8 (the core of the install folder ended, another one not): passed'
}
finally {
  foreach ($p in $procs) {
    if ($p -and -not $p.HasExited) {
      Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
      $null = $p.WaitForExit(5000)
    }
  }
  if (Test-Path -LiteralPath $dir) {
    Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue
  }
}
