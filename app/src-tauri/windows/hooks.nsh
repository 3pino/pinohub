; NSIS hooks (Tauri's `installerHooks`).
;
; 1. Pre-install: if `3pino-works.exe` (CLI) is running during an install/update, rename it on the
;    same volume so extracting the new binary succeeds, then copy it back so cancelling the
;    installer keeps `3pino-works.exe` in place. Remove the renamed copy without `/REBOOTOK` so
;    manual updates do not prompt for a reboot; any locked copy is cleaned up next time.
; 2. Post-install / pre-uninstall (real uninstall only): `3pino-works.exe __path add|remove` puts
;    `$INSTDIR` on the user's PATH and takes it off (crates/cli/src/user_path.rs). NSIS strings
;    are too short to edit PATH. A failure never fails the installation.
; 3. Pre-uninstall (real uninstall only, `$UpdateMode <> 1`): remove the elevated tailnet core
;    scheduled tasks and `%ProgramData%\Pinohub\core` after UAC approval.
; 4. Post-install / pre-uninstall: delete `pinohub.exe`, the CLI's name in v0.3.16-beta.2 and
;    beta.3. A running copy is renamed to `.old` and deleted by a later run.
; 5. Pre-install: end the app and then the core run from `$INSTDIR`, which could not be
;    overwritten while it runs.
;
; `$$` is a literal `$` for NSIS; the PowerShell script is one line, single quotes only.

; nsExec runs the console program without a window.
!macro PINOHUB_PATH Action Failed
  nsExec::Exec /TIMEOUT=30000 '"$INSTDIR\3pino-works.exe" __path ${Action}'
  Pop $0
  ${If} $0 != "0"
    DetailPrint "${Failed}"
  ${EndIf}
  ClearErrors
!macroend

; Moves a CLI file out of the way (a running image can be renamed, not overwritten or
; deleted). $R0 is the new name; the error flag is set when it could not be moved.
!macro PINOHUB_MOVE_ASIDE File
  StrCpy $R0 "${File}.old"
  ClearErrors
  Rename "${File}" "$R0"
  ${If} ${Errors}
    System::Call 'kernel32::GetTickCount() i .r0'
    StrCpy $R0 "${File}.old.$0.$HWNDPARENT"
    ClearErrors
    Rename "${File}" "$R0"
  ${EndIf}
!macroend

!macro PINOHUB_REMOVE_OLD_CLI
  Delete "$INSTDIR\pinohub.exe.old"
  Delete "$INSTDIR\pinohub.exe.old.*"
  Delete "$INSTDIR\pinohub.exe"
  ${If} ${FileExists} "$INSTDIR\pinohub.exe"
    !insertmacro PINOHUB_MOVE_ASIDE "$INSTDIR\pinohub.exe"
  ${EndIf}
  ClearErrors
!macroend

; An app that quits for its update may leave its core running, and one that still runs starts the core again: the app
; is ended first (the template does that only after this hook). The core is chosen by the path of its program, not its
; name: the administrator's core is a copy in ProgramData, which the installer neither ends nor overwrites.
; The path goes through the environment, so that it needs no quoting. `-InputFormat None`: PowerShell would otherwise
; wait on the input nsExec leaves open. Win32_Process, because the installer and what it
; starts are 32-bit, and `Get-Process` does not tell them the path of a 64-bit program. (The Restart Manager, which
; ends the app, waits 30 seconds for a program without a window.)
!macro PINOHUB_END_CORE
  ${If} ${FileExists} "$INSTDIR\pinohub-core.exe"
    !insertmacro CheckIfAppIsRunning "$INSTDIR\${MAINBINARYNAME}.exe" "${PRODUCTNAME}"
    System::Call 'kernel32::SetEnvironmentVariableW(w "PINOHUB_CORE_EXE", w "$INSTDIR\pinohub-core.exe")'
    nsExec::Exec /TIMEOUT=30000 `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -InputFormat None -Command "Get-CimInstance Win32_Process | Where-Object { $$_.ExecutablePath -eq $$env:PINOHUB_CORE_EXE } | ForEach-Object { Stop-Process -Id $$_.ProcessId -Force; Wait-Process -Id $$_.ProcessId -Timeout 10 }"`
    Pop $0
    ClearErrors
  ${EndIf}
!macroend

!macro NSIS_HOOK_PREINSTALL
  !insertmacro PINOHUB_END_CORE
  ; Clean up stale renamed CLI files from prior updates when no longer locked.
  Delete "$INSTDIR\3pino-works.exe.old"
  Delete "$INSTDIR\3pino-works.exe.old.*"
  ${If} ${FileExists} "$INSTDIR\3pino-works.exe"
    !insertmacro PINOHUB_MOVE_ASIDE "$INSTDIR\3pino-works.exe"
    ${IfNot} ${Errors}
      ; Restore the original path via CopyFileW (exact file target) so cancelling after this
      ; hook keeps 3pino-works.exe; the copy is unlocked and can be overwritten by extraction.
      StrCpy $0 "$R0"
      StrCpy $1 "$INSTDIR\3pino-works.exe"
      System::Call 'kernel32::CopyFileW(w r0, w r1, i 0) i .r2'
      ${If} $2 != 0
        ; No /REBOOTOK: a running copy stays until the next update or uninstall instead of
        ; setting the reboot flag.
        Delete "$R0"
      ${Else}
        DetailPrint "CLI を元の名前に戻せませんでした（更新は続けます）"
      ${EndIf}
      ClearErrors
    ${EndIf}
  ${EndIf}
  ClearErrors
!macroend

!macro NSIS_HOOK_POSTINSTALL
  !insertmacro PINOHUB_REMOVE_OLD_CLI
  !insertmacro PINOHUB_PATH add "CLI を PATH に追加できませんでした"
!macroend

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
    Delete "$INSTDIR\3pino-works.exe.old"
    Delete "$INSTDIR\3pino-works.exe.old.*"
    !insertmacro PINOHUB_REMOVE_OLD_CLI
    ; Before the uninstaller deletes the CLI.
    !insertmacro PINOHUB_PATH remove "CLI を PATH から削除できませんでした"
  ${EndIf}
!macroend
