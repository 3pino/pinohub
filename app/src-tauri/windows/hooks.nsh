; NSIS hooks (Tauri's `installerHooks`).
;
; The tun device needs the core to run as an administrator (see docs/tunnel.md): the app sets up three scheduled tasks
; and a copy of the core under %ProgramData%\Pinohub. The uninstaller (not elevated: the app is installed per user)
; takes them away, once the administrator approves (UAC). An update (`/UPDATE`) keeps them.
;
; `$$` is a literal `$` for NSIS; the script is for PowerShell, in one line, with single quotes only.

!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ReadEnvStr $R0 "ProgramData"
    ${If} $R0 != ""
    ${AndIf} ${FileExists} "$R0\Pinohub\*.*"
      ExecShellWait "runas" "powershell.exe" "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -Command $\"Stop-ScheduledTask -TaskName 'Pinohub Core' -ErrorAction SilentlyContinue; Get-Process -Name 'pinohub-core' -ErrorAction SilentlyContinue | Where-Object { $$_.Path -like '*\Pinohub\core\*' } | Stop-Process -Force -ErrorAction SilentlyContinue; Start-Sleep -Seconds 2; Unregister-ScheduledTask -TaskName 'Pinohub Core' -Confirm:$$false -ErrorAction SilentlyContinue; Unregister-ScheduledTask -TaskName 'Pinohub Core Stop' -Confirm:$$false -ErrorAction SilentlyContinue; Unregister-ScheduledTask -TaskName 'Pinohub Core Dns' -Confirm:$$false -ErrorAction SilentlyContinue; Remove-Item -LiteralPath (Join-Path $$env:ProgramData 'Pinohub') -Recurse -Force -ErrorAction SilentlyContinue$\"" SW_HIDE
    ${EndIf}
  ${EndIf}
!macroend
