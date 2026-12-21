; NSIS hooks (Tauri's `installerHooks`).
;
; The tun device needs the core to run as an administrator (see development/tunnel.md): the app sets up three scheduled tasks
; and a copy of the core under %ProgramData%\Pinohub. The uninstaller (not elevated: the app is installed per user)
; takes them away, once the administrator approves (UAC). An update (`/UPDATE`) keeps them.
;
; `$$` is a literal `$` for NSIS; the script is for PowerShell, in one line, with single quotes only.

!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    ReadEnvStr $R0 "ProgramData"
    ${If} $R0 != ""
    ${AndIf} ${FileExists} "$R0\Pinohub\core\*.*"
      ClearErrors
      ExecShellWait "runas" "powershell.exe" "-NoProfile -WindowStyle Hidden -Command $\"$$p=Join-Path ([Environment]::GetFolderPath('CommonApplicationData')) 'Pinohub'; $$d=Join-Path $$p 'core'; $$ErrorActionPreference='SilentlyContinue'; foreach ($$s in @('',' Stop',' Dns')) { $$n='Pinohub Core'+$$s; Stop-ScheduledTask -TaskName $$n; Unregister-ScheduledTask -TaskName $$n -Confirm:$$false }; $$e=Join-Path $$d 'pinohub-core.exe'; Get-Process pinohub-core | Where-Object { $$_.Path -eq $$e } | Stop-Process -Force; $$ErrorActionPreference='Stop'; foreach ($$f in @($$p,$$d)) { if ((Get-Item -LiteralPath $$f -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Unsafe setup directory' } }; Start-Sleep -Seconds 2; [IO.Directory]::Delete($$d,$$true)$\"" SW_HIDE
      ${If} ${Errors}
        Abort
      ${EndIf}
    ${EndIf}
  ${EndIf}
!macroend
