; NSIS hooks (Tauri's `installerHooks`).
;
; 1. Pre-install: if `pinohub.exe` (CLI) is running during an install/update, rename it on the
;    same volume so extracting the new binary succeeds, then copy it back so cancelling the
;    installer keeps `pinohub.exe` in place. Remove the renamed copy without `/REBOOTOK` so
;    manual updates do not prompt for a reboot; any locked copy is cleaned up next time.
; 2. Post-install / pre-uninstall (real uninstall only): `pinohub.exe __path add|remove` puts
;    `$INSTDIR` on the user's PATH and takes it off (crates/cli/src/user_path.rs). NSIS strings
;    are too short to edit PATH. A failure never fails the installation.
; 3. Pre-uninstall (real uninstall only, `$UpdateMode <> 1`): remove the elevated tailnet core
;    scheduled tasks and `%ProgramData%\Pinohub\core` after UAC approval.
;
; `$$` is a literal `$` for NSIS; the PowerShell script is one line, single quotes only.

; nsExec runs the console program without a window.
!macro PINOHUB_PATH Action Failed
  nsExec::Exec /TIMEOUT=30000 '"$INSTDIR\pinohub.exe" __path ${Action}'
  Pop $0
  ${If} $0 != "0"
    DetailPrint "${Failed}"
  ${EndIf}
  ClearErrors
!macroend

!macro NSIS_HOOK_PREINSTALL
  ; Clean up stale renamed CLI files from prior updates when no longer locked.
  Delete "$INSTDIR\pinohub.exe.old"
  Delete "$INSTDIR\pinohub.exe.old.*"
  ${If} ${FileExists} "$INSTDIR\pinohub.exe"
    StrCpy $R0 "$INSTDIR\pinohub.exe.old"
    ClearErrors
    Rename "$INSTDIR\pinohub.exe" "$R0"
    ${If} ${Errors}
      System::Call 'kernel32::GetTickCount() i .r0'
      StrCpy $R0 "$INSTDIR\pinohub.exe.old.$0.$HWNDPARENT"
      ClearErrors
      Rename "$INSTDIR\pinohub.exe" "$R0"
    ${EndIf}
    ${IfNot} ${Errors}
      ; Restore the original path via CopyFileW (exact file target) so cancelling after this
      ; hook keeps pinohub.exe; the copy is unlocked and can be overwritten by extraction.
      StrCpy $0 "$R0"
      StrCpy $1 "$INSTDIR\pinohub.exe"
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
    Delete "$INSTDIR\pinohub.exe.old"
    Delete "$INSTDIR\pinohub.exe.old.*"
    ; Before the uninstaller deletes the CLI.
    !insertmacro PINOHUB_PATH remove "CLI を PATH から削除できませんでした"
  ${EndIf}
!macroend
