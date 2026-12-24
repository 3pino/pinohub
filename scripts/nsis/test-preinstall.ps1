# Verifies NSIS_HOOK_PREINSTALL on Windows:
# 1. Unlocked pinohub.exe stays intact and stale .old files are removed.
# 2. Running pinohub.exe stays intact after PREINSTALL (cancel keeps CLI) without reboot flag.
# 3. Overwriting pinohub.exe succeeds while the old process is still running.
# 4. A second update while .old is locked uses the fallback rename and still restores pinohub.exe.
# 5. Once processes exit, stale .old files are cleaned up on the next run.
$ErrorActionPreference = 'Stop'

$scriptDir = Split-Path -Parent $MyInvocation.MyCommand.Path
$harness = Join-Path $scriptDir 'cli-preinstall-harness.exe'
$sleeper = Join-Path $scriptDir 'cli-preinstall-sleeper.exe'
if (-not (Test-Path -LiteralPath $harness -PathType Leaf)) {
  throw "missing $harness"
}
if (-not (Test-Path -LiteralPath $sleeper -PathType Leaf)) {
  throw "missing $sleeper"
}

$base = Join-Path ([System.IO.Path]::GetTempPath()) ("pinohub-preinstall-" + [Guid]::NewGuid().ToString('N'))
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
  $cliPath = Join-Path $dir 'pinohub.exe'
  $oldPath = Join-Path $dir 'pinohub.exe.old'
  $sleeperHash = (Get-FileHash -LiteralPath $sleeper -Algorithm SHA256).Hash

  # 1. Unlocked pinohub.exe + stale .old files
  [System.IO.File]::WriteAllBytes($cliPath, [System.Text.Encoding]::ASCII.GetBytes('cli-v1'))
  $v1Hash = (Get-FileHash -LiteralPath $cliPath -Algorithm SHA256).Hash
  [System.IO.File]::WriteAllBytes($oldPath, [System.Text.Encoding]::ASCII.GetBytes('stale-old'))
  [System.IO.File]::WriteAllBytes((Join-Path $dir 'pinohub.exe.old.999.1'), [System.Text.Encoding]::ASCII.GetBytes('stale-old-fallback'))
  Invoke-Harness
  Assert-Hash $cliPath $v1Hash 'case1-unlocked'
  $leftovers = @(Get-ChildItem -LiteralPath $dir -Filter 'pinohub.exe.old*')
  if ($leftovers.Count -ne 0) {
    throw "case1-unlocked: stale .old remained: $($leftovers.Name -join ', ')"
  }
  Write-Host 'case 1 (unlocked + stale cleanup): passed'

  # 2. Running pinohub.exe (cancel scenario)
  Copy-Item -LiteralPath $sleeper -Destination $cliPath -Force
  $p1 = Start-Process -FilePath $cliPath -PassThru
  $procs += $p1
  Start-Sleep -Milliseconds 300
  if ($p1.HasExited) { throw 'case2-running: sleeper 1 exited early' }
  $beforeMove = (Get-Item -LiteralPath $cliPath).CreationTimeUtc.Ticks
  Invoke-Harness
  if ($p1.HasExited) { throw 'case2-running: sleeper 1 stopped unexpectedly' }
  $dirListing = (Get-ChildItem -LiteralPath $dir | ForEach-Object { "$($_.Name) ($($_.Length))" }) -join ', '
  Write-Host "case 2 dir after harness: $dirListing"
  Assert-Hash $cliPath $sleeperHash 'case2-running-cancel-keeps-cli'
  $oldFiles = @(Get-ChildItem -LiteralPath $dir -Filter 'pinohub.exe.old*')
  if ($oldFiles.Count -eq 0) {
    $afterMove = (Get-Item -LiteralPath $cliPath).CreationTimeUtc.Ticks
    $overwriteResult = try {
      [System.IO.File]::WriteAllBytes($cliPath, [System.Text.Encoding]::ASCII.GetBytes('overwrite-probe'))
      'ok'
    } catch { "ERR: $($_.Exception.Message)" }
    $probePath = Join-Path $dir 'probe.exe'
    Copy-Item -LiteralPath $sleeper -Destination $probePath -Force
    $pp = Start-Process -FilePath $probePath -PassThru
    $procs += $pp
    Start-Sleep -Milliseconds 300
    $probeMove = try { [System.IO.File]::Move($probePath, "$probePath.old"); 'ok' } catch { "ERR: $($_.Exception.Message)" }
    $probeCopy = try { [System.IO.File]::Copy("$probePath.old", $probePath, $true); 'ok' } catch { "ERR: $($_.Exception.Message)" }
    $probeDel = try { [System.IO.File]::Delete("$probePath.old"); 'ok' } catch { "ERR: $($_.Exception.Message)" }
    $probeListing = (Get-ChildItem -LiteralPath $dir -Filter 'probe*' | ForEach-Object { "$($_.Name) ($($_.Length))" }) -join ', '
    throw "case2-running: no .old* (dir: $dirListing; created before=$beforeMove after=$afterMove; overwrite=$overwriteResult; probe move=$probeMove copy=$probeCopy del=$probeDel listing=$probeListing)"
  }
  Write-Host "case 2 (running cancel keeps pinohub.exe, no reboot flag, old=$($oldFiles.Name -join ',')): passed"

  # 3. Overwrite while old process is still running (update scenario)
  $v2Bytes = [System.Text.Encoding]::ASCII.GetBytes('cli-v2-replacement')
  [System.IO.File]::WriteAllBytes($cliPath, $v2Bytes)
  $v2Hash = (Get-FileHash -LiteralPath $cliPath -Algorithm SHA256).Hash
  if ($p1.HasExited) { throw 'case3-overwrite: sleeper 1 stopped unexpectedly' }
  Assert-Hash $cliPath $v2Hash 'case3-overwrite'
  Write-Host 'case 3 (overwrite while running): passed'

  # 4. Second running update while pinohub.exe.old is still locked (fallback rename)
  Copy-Item -LiteralPath $sleeper -Destination $cliPath -Force
  $p2 = Start-Process -FilePath $cliPath -PassThru
  $procs += $p2
  Start-Sleep -Milliseconds 300
  if ($p2.HasExited) { throw 'case4-fallback: sleeper 2 exited early' }
  Invoke-Harness
  if ($p1.HasExited -or $p2.HasExited) { throw 'case4-fallback: sleeper stopped unexpectedly' }
  Assert-Hash $cliPath $sleeperHash 'case4-fallback-keeps-cli'
  $fallbacks = @(Get-ChildItem -LiteralPath $dir -Filter 'pinohub.exe.old.*')
  if ($fallbacks.Count -eq 0) {
    throw 'case4-fallback: expected fallback pinohub.exe.old.<tick>.<hwnd>'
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
  $leftovers = @(Get-ChildItem -LiteralPath $dir -Filter 'pinohub.exe.old*')
  if ($leftovers.Count -ne 0) {
    throw "case5-cleanup: stale .old remained: $($leftovers.Name -join ', ')"
  }
  Write-Host 'case 5 (cleanup after exit): passed'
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
